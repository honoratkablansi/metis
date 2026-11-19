// The real Backend: a wallet SDK wallet plus midnight-js providers.

import { mkdirSync, readFileSync } from 'node:fs';
import { join } from 'node:path';
import type { Backend, Config, TxInfo, WalletStatus } from './service.js';
import {
  address,
  balances,
  currentState,
  isSynced,
  openWallet,
  registerDust,
  unregisteredNight,
  waitSynced,
  type Endpoints,
  type Proving,
  type Wallet,
} from './wallet.js';
import { cachedKeyMaterial, paramSource, paramsCacheDir, prefetch } from './prover.js';
import { deploy, isNotarized, loadNotary, makeProviders, notarize, type Notary, type Providers } from './notary.js';

export class MidnightBackend implements Backend {
  private wallet: Wallet | null = null;
  private providers: Providers | null = null;
  private notary: Notary | null = null;
  private config: Config | null = null;

  constructor(
    private readonly artifactsDir: string,
    private readonly log: (msg: string) => void = () => {},
  ) {}

  /**
   * In-process proving: Midnight's key material through the disk cache, and
   * a background prefetch of what a notarization needs, so a first run's
   * download overlaps the wallet sync. A failed prefetch is only logged: the
   * proof that needs the file tries again and reports the error.
   */
  private proving(config: Config): Proving {
    if (config.prover === 'http') return { kind: 'http', url: config.proofServerUrl! };
    const dir = config.paramsDir ?? paramsCacheDir();
    const source = paramSource();
    const keyMaterial = cachedKeyMaterial({ dir, source, log: (m) => this.log(`params: ${m}`) });
    const started = Date.now();
    const contractIr = readFileSync(join(this.artifactsDir, 'zkir', 'notarize.bzkir'));
    prefetch(keyMaterial, [contractIr]).then(
      (ks) => {
        const s = keyMaterial.stats();
        this.log(
          `params: ready in ${((Date.now() - started) / 1000).toFixed(1)} s (k = ${ks.join(', ')}; ` +
            `${s.hits} cached, ${s.downloads} downloaded, ${(s.downloadedBytes / 1e6).toFixed(1)} MB) in ${dir}`,
        );
      },
      (err: unknown) => this.log(`params: prefetch failed: ${err instanceof Error ? err.message : String(err)}`),
    );
    return { kind: 'inProcess', keyMaterial };
  }

  async start(config: Config, seed: Uint8Array): Promise<{ address: string }> {
    mkdirSync(config.dataDir, { recursive: true, mode: 0o700 });
    const ep: Endpoints = {
      networkId: config.networkId,
      nodeWs: config.nodeUrl,
      indexerHttp: config.indexerUrl,
      indexerWs: config.indexerWsUrl,
      proving: this.proving(config),
    };
    this.notary = await loadNotary(this.artifactsDir);
    this.wallet = await openWallet(ep, seed);
    this.providers = makeProviders(ep, this.wallet, this.notary, config.dataDir, seed);
    this.config = config;
    return { address: address(this.wallet) };
  }

  private parts(): { wallet: Wallet; providers: Providers; notary: Notary; config: Config } {
    if (!this.wallet || !this.providers || !this.notary || !this.config) throw new Error('backend not started');
    return { wallet: this.wallet, providers: this.providers, notary: this.notary, config: this.config };
  }

  async status(): Promise<WalletStatus> {
    const s = await currentState(this.parts().wallet);
    const b = balances(s);
    return { synced: isSynced(s), night: b.night, dust: b.dust, unregisteredNightUtxos: unregisteredNight(s).length };
  }

  async waitSynced(timeoutMs: number): Promise<void> {
    await waitSynced(this.parts().wallet, timeoutMs);
  }

  async proofServerUp(): Promise<boolean> {
    const url = this.parts().config.proofServerUrl;
    if (url === null) return false;
    const base = url.replace(/\/+$/, '');
    try {
      const res = await fetch(`${base}/health`, { signal: AbortSignal.timeout(5000) });
      return res.ok;
    } catch {
      return false;
    }
  }

  isNotarized(contractAddress: string, commitment: Uint8Array): Promise<boolean | null> {
    const { providers, notary } = this.parts();
    return isNotarized(providers, notary, contractAddress, commitment);
  }

  notarize(contractAddress: string, commitment: Uint8Array): Promise<TxInfo> {
    const { providers, notary } = this.parts();
    return notarize(providers, notary, contractAddress, commitment);
  }

  async registerDust(): Promise<{ txId: string; utxos: number } | undefined> {
    const { wallet } = this.parts();
    const s = await currentState(wallet);
    const utxos = unregisteredNight(s).length;
    const txId = await registerDust(wallet, s);
    return txId === undefined ? undefined : { txId, utxos };
  }

  deploy(): Promise<TxInfo & { contractAddress: string }> {
    const { providers, notary } = this.parts();
    return deploy(providers, notary);
  }

  async stop(): Promise<void> {
    const w = this.wallet;
    this.wallet = null;
    await w?.facade.stop();
  }
}
