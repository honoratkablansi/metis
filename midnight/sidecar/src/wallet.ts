// A headless Midnight wallet from a 32-byte seed: wallet SDK 2.0.1
// (`@midnightntwrk/wallet-sdk-facade` 5.0.1), shaped like midnight-js
// testkit 5.0.1's FluentWalletBuilder. Used by the sidecar and by the devnet
// funding script.

import { WebSocket } from 'ws';
import * as Rx from 'rxjs';
import {
  DustWallet,
  InMemoryTransactionHistoryStorage,
  PublicKey,
  ShieldedWallet,
  UnshieldedWallet,
  WalletEntrySchema,
  WalletFacade,
  WalletSeeds,
  createKeystore,
  isInsufficientDustForFeeError,
  mergeWalletEntries,
  type DefaultConfiguration,
  type FacadeState,
  type UnshieldedKeystore,
  type UtxoWithMeta,
} from '@midnightntwrk/wallet-sdk';
import { ZswapSecretKeys, DustSecretKey, unshieldedToken } from '@midnightntwrk/ledger-v9';
import type { KeyMaterialProvider } from './prover.js';

// The wallet SDK's indexer client subscribes over WebSocket; Node 22 has no
// global WebSocket that speaks the graphql-ws subprotocol the way `ws` does.
(globalThis as { WebSocket?: unknown }).WebSocket ??= WebSocket;

export type Endpoints = {
  networkId: string;
  /** Node WebSocket RPC, e.g. ws://127.0.0.1:19944 */
  nodeWs: string;
  /** Indexer GraphQL over HTTP, e.g. http://127.0.0.1:18088/api/v4/graphql */
  indexerHttp: string;
  /** Indexer GraphQL over WebSocket, e.g. ws://127.0.0.1:18088/api/v4/graphql/ws */
  indexerWs: string;
  /** Where proofs are made: a proof server, or this process (option C). */
  proving: Proving;
};

export type Proving =
  /** A proof server, e.g. http://127.0.0.1:16300 */
  | { kind: 'http'; url: string }
  /** The WASM prover in this process, reading Midnight's key material through `keyMaterial`. */
  | { kind: 'inProcess'; keyMaterial: KeyMaterialProvider };

export type Wallet = {
  facade: WalletFacade;
  seeds: WalletSeeds;
  keystore: UnshieldedKeystore;
  zswapKeys: ZswapSecretKeys;
  dustKey: DustSecretKey;
};

/** The NIGHT token type, as wallet balances key it. */
export const NIGHT = (): string => unshieldedToken().raw;

function configuration(ep: Endpoints, additionalFeeOverhead: bigint): DefaultConfiguration {
  return {
    networkId: ep.networkId as DefaultConfiguration['networkId'],
    relayURL: new URL(ep.nodeWs),
    // The wallet proves its own parts (the DUST fee spend) here.
    ...(ep.proving.kind === 'http'
      ? { provingServerUrl: new URL(ep.proving.url) }
      : { provers: { v9: { kind: 'wasm' as const, keyMaterialProvider: ep.proving.keyMaterial } } }),
    indexerClientConnection: { indexerHttpUrl: ep.indexerHttp, indexerWsUrl: ep.indexerWs },
    txHistoryStorage: new InMemoryTransactionHistoryStorage(WalletEntrySchema, mergeWalletEntries),
    costParameters: { feeBlocksMargin: 5, additionalFeeOverhead },
  };
}

/**
 * Build and start a wallet. The seed bytes stay with the caller; the SDK
 * derives the three per-wallet seeds (account 0, index 0) from them.
 */
export async function openWallet(
  ep: Endpoints,
  seed: Uint8Array,
  opts: { additionalFeeOverhead?: bigint } = {},
): Promise<Wallet> {
  const seeds = WalletSeeds.fromMasterSeed(seed);
  const config = configuration(ep, opts.additionalFeeOverhead ?? 0n);
  const keystore = createKeystore(
    { kind: 'schnorr', secret: seeds.unshielded },
    config.networkId,
  );
  const facade = await WalletFacade.init({
    configuration: config,
    shielded: (c) => ShieldedWallet(c).startWithSeed(seeds.shielded),
    unshielded: (c) => UnshieldedWallet(c).startWithPublicKey(PublicKey.fromKeyStore(keystore)),
    dust: (c) => DustWallet(c).startWithSeed(seeds.dust),
  });
  await facade.start(seeds);
  return {
    facade,
    seeds,
    keystore,
    zswapKeys: ZswapSecretKeys.fromSeed(seeds.shielded),
    dustKey: DustSecretKey.fromSeed(seeds.dust),
  };
}

/** Fully synced: all three wallets caught up, settled on one protocol version. */
export function isSynced(s: FacadeState): boolean {
  return (
    s.shielded.progress.isStrictlyComplete() &&
    s.dust.progress.isStrictlyComplete() &&
    s.unshielded.progress.isStrictlyComplete() === true &&
    s.protocol._tag === 'Settled'
  );
}

/** Wait until synced, or reject after `timeoutMs` without progress. */
export function waitSynced(w: Wallet, timeoutMs: number): Promise<FacadeState> {
  return Rx.firstValueFrom(
    w.facade.state().pipe(
      Rx.filter(isSynced),
      Rx.timeout({
        first: timeoutMs,
        with: () => Rx.throwError(() => new SyncTimeout(timeoutMs)),
      }),
    ),
  );
}

export class SyncTimeout extends Error {
  constructor(readonly timeoutMs: number) {
    super(`wallet not synced after ${Math.round(timeoutMs / 1000)} s`);
  }
}

/** The latest state, synced or not. */
export function currentState(w: Wallet): Promise<FacadeState> {
  return Rx.firstValueFrom(w.facade.state());
}

export type Balances = { night: bigint; dust: bigint };

export function balances(s: FacadeState): Balances {
  return {
    night: s.unshielded.balances[NIGHT()] ?? 0n,
    dust: s.dust.balance(new Date()),
  };
}

/** Bech32m unshielded address (where tNIGHT is sent). */
export function address(w: Wallet): string {
  return w.keystore.getBech32Address().asString();
}

/** NIGHT UTXOs not yet registered for DUST generation. */
export function unregisteredNight(s: FacadeState): UtxoWithMeta[] {
  return s.unshielded.availableCoins.filter(
    (c) => c.utxo.type === NIGHT() && c.meta.registeredForDustGeneration === false,
  );
}

/**
 * Register every unregistered NIGHT UTXO for DUST generation. Returns the
 * transaction id, or `undefined` when there was nothing to register.
 *
 * A first registration pays its fee from the DUST its NIGHT has generated so
 * far. When that is not enough yet, the SDK says when it will be: wait for it
 * (up to `maxWaitMs`) and try once more.
 */
export async function registerDust(w: Wallet, s: FacadeState, maxWaitMs = 300_000): Promise<string | undefined> {
  const utxos = unregisteredNight(s);
  if (utxos.length === 0) return undefined;
  const register = () =>
    w.facade.registerNightUtxosForDustGeneration(utxos, w.keystore.getPublicKey(), (payload) =>
      w.keystore.signDataAsync(payload),
    );
  const recipe = await register().catch(async (error: unknown) => {
    if (!isInsufficientDustForFeeError(error) || error.estimate._tag !== 'Reachable') throw error;
    const timeoutMs = Math.min(Number(error.estimate.seconds) * 1000 + 60_000, maxWaitMs);
    await w.facade.waitForGeneratedDust(utxos, error.fee, { timeoutMs });
    return register();
  });
  const tx = await w.facade.finalizeRecipe(recipe);
  return w.facade.submitTransaction(tx);
}

/** Wait until `pred` holds for the wallet state, or reject after `timeoutMs`. */
export function waitFor(
  w: Wallet,
  pred: (s: FacadeState) => boolean,
  timeoutMs: number,
  what: string,
): Promise<FacadeState> {
  return Rx.firstValueFrom(
    w.facade.state().pipe(
      Rx.filter(pred),
      Rx.timeout({
        first: timeoutMs,
        with: () => Rx.throwError(() => new Error(`timed out after ${timeoutMs / 1000} s waiting for ${what}`)),
      }),
    ),
  );
}

export function hexToBytes(hex: string): Uint8Array {
  if (!/^([0-9a-fA-F]{2})*$/.test(hex)) throw new Error('not hex');
  return Uint8Array.from(Buffer.from(hex, 'hex'));
}
