// The sidecar's methods (docs/NOTARIZE.md §4), over a Backend that does the
// Midnight work. Validation, ordering and error mapping live here so they can
// be tested with a mock backend.

import { classify, rpcError, RpcError } from './errors.js';
import type { Handler } from './rpc.js';

/** Where proofs are made: at a proof server over HTTP, or in this process (option C). */
export type ProverMode = 'inProcess' | 'http';
export const PROVER_MODES: readonly ProverMode[] = ['inProcess', 'http'];

export type Config = {
  networkId: string;
  /** Node WebSocket RPC URL (ws:// or wss://). */
  nodeUrl: string;
  /** Indexer GraphQL HTTP URL. */
  indexerUrl: string;
  /** Indexer GraphQL WebSocket URL. Default: indexerUrl with ws(s):// and "/ws" appended. */
  indexerWsUrl: string;
  /** Where proofs are made: a proof server (`http`, the default) or this process (`inProcess`). */
  prover: ProverMode;
  /** Proof server base URL. Required for `http`; ignored by `inProcess`. */
  proofServerUrl: string | null;
  /**
   * `inProcess`: where Midnight's proving parameters are cached. Default: as the
   * ledger picks it ($MIDNIGHT_PP, $XDG_CACHE_HOME/midnight/zk-params, ~/.cache/midnight/zk-params).
   */
  paramsDir: string | null;
  /** Notary contract address (hex). Needed by `notarize`; `deploy` sets it. */
  contractAddress: string | null;
  /** Directory for the sidecar's own state (private-state store). Created if missing. */
  dataDir: string;
  /** Allow `deploy`. Default: only on `undeployed`. */
  allowDeploy: boolean;
  /** How long `notarize`, `registerDust` and `deploy` wait for the wallet to sync. */
  syncTimeoutMs: number;
  /** Faucet page shown by `fundingInfo`; default per network. */
  faucetUrl: string | null;
};

export type WalletStatus = {
  synced: boolean;
  night: bigint;
  dust: bigint;
  /** NIGHT UTXOs not yet registered for DUST generation. */
  unregisteredNightUtxos: number;
};

export type TxInfo = {
  txHash: string;
  txId: string;
  blockHeight: number;
  blockTimeMs?: number | undefined;
  /** Fee paid (SPECK, decimal string), when known. */
  feePaid?: string | undefined;
  /** Where the time went (milliseconds), when the backend measured it. */
  timingsMs?: Record<string, number>;
};

/** What the sidecar needs from Midnight. `main.ts` wires the real one. */
export interface Backend {
  start(config: Config, seed: Uint8Array): Promise<{ address: string }>;
  status(): Promise<WalletStatus>;
  /** Resolves when synced; rejects (any error) after `timeoutMs`. */
  waitSynced(timeoutMs: number): Promise<void>;
  proofServerUp(): Promise<boolean>;
  /** `null`: no contract at that address. */
  isNotarized(contractAddress: string, commitment: Uint8Array): Promise<boolean | null>;
  notarize(contractAddress: string, commitment: Uint8Array): Promise<TxInfo>;
  registerDust(): Promise<{ txId: string; utxos: number } | undefined>;
  deploy(): Promise<TxInfo & { contractAddress: string }>;
  stop(): Promise<void>;
}

export const DEFAULT_SYNC_TIMEOUT_MS = 120_000;

const FAUCETS: Record<string, string> = {
  preview: 'https://faucet.preview.midnight.network/',
  preprod: 'https://faucet.preprod.midnight.network/',
};

// ----- validation ------------------------------------------------------------

function asObject(params: unknown): Record<string, unknown> {
  if (typeof params !== 'object' || params === null || Array.isArray(params)) {
    throw rpcError('INVALID_PARAMS', 'params must be an object');
  }
  return params as Record<string, unknown>;
}

function noOtherKeys(p: Record<string, unknown>, allowed: readonly string[]): void {
  const extra = Object.keys(p).filter((k) => !allowed.includes(k));
  if (extra.length > 0) throw rpcError('INVALID_PARAMS', `unknown parameter(s): ${extra.join(', ')}`);
}

function str(p: Record<string, unknown>, key: string, required: true): string;
function str(p: Record<string, unknown>, key: string, required: false): string | undefined;
function str(p: Record<string, unknown>, key: string, required: boolean): string | undefined {
  const v = p[key];
  if (v === undefined || v === null) {
    if (required) throw rpcError('INVALID_PARAMS', `${key} is required`);
    return undefined;
  }
  if (typeof v !== 'string' || v.trim() === '') throw rpcError('INVALID_PARAMS', `${key} must be a non-empty string`);
  return v;
}

function url(p: Record<string, unknown>, key: string, schemes: readonly string[], required: true): string;
function url(p: Record<string, unknown>, key: string, schemes: readonly string[], required: false): string | undefined;
function url(p: Record<string, unknown>, key: string, schemes: readonly string[], required: boolean): string | undefined {
  const v = required ? str(p, key, true) : str(p, key, false);
  if (v === undefined) return undefined;
  let u: URL;
  try {
    u = new URL(v);
  } catch {
    throw rpcError('INVALID_PARAMS', `${key} is not a URL`);
  }
  if (!schemes.includes(u.protocol)) {
    throw rpcError('INVALID_PARAMS', `${key} must start with ${schemes.map((s) => `${s}//`).join(' or ')}`);
  }
  return v;
}

/** Hex of exactly `bytes` bytes (an optional 0x prefix is accepted), as bytes. */
export function hexBytes(v: unknown, key: string, bytes: number): Uint8Array {
  if (typeof v !== 'string') throw rpcError('INVALID_PARAMS', `${key} must be a hex string`);
  const hex = v.startsWith('0x') ? v.slice(2) : v;
  if (hex.length !== bytes * 2 || !/^[0-9a-fA-F]*$/.test(hex)) {
    throw rpcError('INVALID_PARAMS', `${key} must be ${bytes} bytes of hex (${bytes * 2} digits)`);
  }
  return Uint8Array.from(Buffer.from(hex, 'hex'));
}

/** A contract address as the indexer writes it: hex, lower case, no prefix. */
export function contractAddress(v: unknown, key = 'contractAddress'): string {
  if (typeof v !== 'string') throw rpcError('INVALID_PARAMS', `${key} must be a hex string`);
  const hex = (v.startsWith('0x') ? v.slice(2) : v).toLowerCase();
  if (hex.length === 0 || hex.length % 2 !== 0 || hex.length > 128 || !/^[0-9a-f]*$/.test(hex)) {
    throw rpcError('INVALID_PARAMS', `${key} must be a hex contract address`);
  }
  return hex;
}

const INIT_KEYS = [
  'networkId',
  'nodeUrl',
  'indexerUrl',
  'indexerWsUrl',
  'proofServerUrl',
  'prover',
  'paramsDir',
  'contractAddress',
  'dataDir',
  'seed',
  'allowDeploy',
  'syncTimeoutMs',
  'faucetUrl',
] as const;

/**
 * Validate `init` params. The seed is checked but never echoed: error
 * messages name the key only.
 */
export function parseInit(params: unknown): { config: Config; seed: Uint8Array } {
  const p = asObject(params);
  noOtherKeys(p, INIT_KEYS);
  const networkId = str(p, 'networkId', true);
  if (!/^[a-z0-9-]+$/.test(networkId)) throw rpcError('INVALID_PARAMS', 'networkId must be lower-case letters, digits and -');
  const indexerUrl = url(p, 'indexerUrl', ['http:', 'https:'], true);
  const indexerWsUrl =
    url(p, 'indexerWsUrl', ['ws:', 'wss:'], false) ??
    `${indexerUrl.replace(/^http/, 'ws').replace(/\/+$/, '')}/ws`;
  const seed = hexBytes(p.seed, 'seed', 32);
  const allowDeploy = p.allowDeploy ?? networkId === 'undeployed';
  if (typeof allowDeploy !== 'boolean') throw rpcError('INVALID_PARAMS', 'allowDeploy must be a boolean');
  const prover = p.prover ?? 'http';
  if (typeof prover !== 'string' || !(PROVER_MODES as readonly string[]).includes(prover)) {
    throw rpcError('INVALID_PARAMS', `prover must be one of ${PROVER_MODES.map((m) => `"${m}"`).join(', ')}`);
  }
  const syncTimeoutMs = p.syncTimeoutMs ?? DEFAULT_SYNC_TIMEOUT_MS;
  if (typeof syncTimeoutMs !== 'number' || !Number.isInteger(syncTimeoutMs) || syncTimeoutMs < 0 || syncTimeoutMs > 3_600_000) {
    throw rpcError('INVALID_PARAMS', 'syncTimeoutMs must be a whole number of milliseconds, at most one hour');
  }
  const config: Config = {
    networkId,
    nodeUrl: url(p, 'nodeUrl', ['ws:', 'wss:'], true),
    indexerUrl,
    indexerWsUrl,
    prover: prover as ProverMode,
    proofServerUrl:
      prover === 'http' ? url(p, 'proofServerUrl', ['http:', 'https:'], true) : (url(p, 'proofServerUrl', ['http:', 'https:'], false) ?? null),
    paramsDir: str(p, 'paramsDir', false) ?? null,
    contractAddress: p.contractAddress === undefined || p.contractAddress === null ? null : contractAddress(p.contractAddress),
    dataDir: str(p, 'dataDir', true),
    allowDeploy,
    syncTimeoutMs,
    faucetUrl: url(p, 'faucetUrl', ['http:', 'https:'], false) ?? FAUCETS[networkId] ?? null,
  };
  return { config, seed };
}

// ----- methods ---------------------------------------------------------------

export type Service = {
  handlers: Record<string, Handler>;
  /** Resolves once `shutdown` (or `close`) has stopped the backend. */
  closed: Promise<void>;
  close(): Promise<void>;
};

export function createService(backend: Backend, log: (msg: string) => void = () => {}): Service {
  let config: Config | null = null;
  let address: string | null = null;
  let starting: Promise<void> | null = null;
  let stopping = false;
  // Transactions go one at a time: the wallet books coins per transaction and
  // two concurrent ones would race for the same DUST.
  let queue: Promise<unknown> = Promise.resolve();
  let resolveClosed!: () => void;
  const closed = new Promise<void>((r) => (resolveClosed = r));

  const ready = (): Config => {
    if (stopping) throw rpcError('SHUTTING_DOWN', 'the sidecar is shutting down');
    if (!config || !address) throw rpcError('NOT_INITIALIZED', 'call init first');
    return config;
  };

  const serial = <T>(f: () => Promise<T>): Promise<T> => {
    const run = queue.then(f, f);
    queue = run.catch(() => {});
    return run;
  };

  const where = () => ({
    proofServer: config?.prover === 'http' ? (config.proofServerUrl ?? undefined) : undefined,
    node: config?.nodeUrl,
    indexer: config?.indexerUrl,
  });

  const synced = async (c: Config): Promise<void> => {
    try {
      await backend.waitSynced(c.syncTimeoutMs);
    } catch {
      throw rpcError('NOT_SYNCED', `the wallet is not synced yet (waited ${Math.round(c.syncTimeoutMs / 1000)} s); try again later`);
    }
  };

  const proofServer = async (c: Config): Promise<void> => {
    if (c.prover !== 'http') return;
    if (!(await backend.proofServerUp())) {
      throw rpcError('PROOF_SERVER_DOWN', `no proof server at ${c.proofServerUrl}: start it (docker) and try again`);
    }
  };

  const close = async (): Promise<void> => {
    if (stopping) return closed;
    stopping = true;
    try {
      await starting?.catch(() => {});
      await queue.catch(() => {});
      await backend.stop();
    } finally {
      resolveClosed();
    }
  };

  const handlers: Record<string, Handler> = {
    async init(params) {
      if (stopping) throw rpcError('SHUTTING_DOWN', 'the sidecar is shutting down');
      if (config || starting) throw rpcError('ALREADY_INITIALIZED', 'init was already called');
      const parsed = parseInit(params);
      let started!: { address: string };
      starting = (async () => {
        started = await backend.start(parsed.config, parsed.seed);
      })();
      try {
        await starting;
      } catch (err) {
        starting = null;
        throw classify(err, {
          proofServer: parsed.config.proofServerUrl ?? undefined,
          node: parsed.config.nodeUrl,
          indexer: parsed.config.indexerUrl,
        });
      } finally {
        parsed.seed.fill(0);
      }
      config = parsed.config;
      address = started.address;
      log(`started on ${config.networkId}, address ${address}, proving ${config.prover === 'http' ? `at ${config.proofServerUrl}` : 'in process'}`);
      return { network: config.networkId, address, contractAddress: config.contractAddress, prover: config.prover };
    },

    async status(params) {
      noOtherKeys(asObject(params), []);
      const c = ready();
      const [s, proofServerUp] = await Promise.all([
        backend.status(),
        c.prover === 'http' ? backend.proofServerUp() : Promise.resolve(null),
      ]);
      return {
        network: c.networkId,
        address,
        contractAddress: c.contractAddress,
        synced: s.synced,
        prover: c.prover,
        proofServer: proofServerUp,
        balances: { night: s.night, dust: s.dust },
        unregisteredNightUtxos: s.unregisteredNightUtxos,
      };
    },

    async fundingInfo(params) {
      noOtherKeys(asObject(params), []);
      const c = ready();
      return { network: c.networkId, address, faucetUrl: c.faucetUrl };
    },

    registerDust(params) {
      noOtherKeys(asObject(params), []);
      const c = ready();
      return serial(async () => {
        await synced(c);
        const s = await backend.status();
        if (s.unregisteredNightUtxos === 0) {
          if (s.night === 0n) throw rpcError('NO_FUNDS', `no tNIGHT yet: send some to ${address}`, { address, faucetUrl: c.faucetUrl });
          return { registered: 0, txId: null };
        }
        await proofServer(c);
        try {
          const r = await backend.registerDust();
          return r ? { registered: r.utxos, txId: r.txId } : { registered: 0, txId: null };
        } catch (err) {
          throw classify(err, where());
        }
      });
    },

    notarize(params) {
      const p = asObject(params);
      noOtherKeys(p, ['commitment']);
      const commitment = hexBytes(p.commitment, 'commitment', 32);
      const c = ready();
      return serial(async () => {
        const contract = c.contractAddress;
        if (!contract) throw rpcError('NO_CONTRACT', 'no notary contract address is set');
        const t0 = Date.now();
        await synced(c);
        const tSynced = Date.now();
        const lookup = async () => {
          try {
            return await backend.isNotarized(contract, commitment);
          } catch (err) {
            throw classify(err, where());
          }
        };
        const before = await lookup();
        if (before === null) throw rpcError('NO_CONTRACT', `no contract at ${contract} on ${c.networkId}`);
        if (before) return { alreadyNotarized: true };
        const s = await backend.status();
        if (s.dust === 0n) {
          throw rpcError(
            s.night === 0n ? 'NO_FUNDS' : 'NO_DUST',
            s.night === 0n ? `no tNIGHT yet: send some to ${address}` : 'no DUST to pay the fee: call registerDust and wait for DUST to accrue',
            { address, faucetUrl: c.faucetUrl },
          );
        }
        await proofServer(c);
        try {
          const tx = await backend.notarize(contract, commitment);
          const done = Date.now();
          log(`notarized in block ${tx.blockHeight} (tx ${tx.txHash})`);
          return {
            txHash: tx.txHash,
            txId: tx.txId,
            blockHeight: tx.blockHeight,
            ...(tx.blockTimeMs === undefined ? {} : { blockTimeMs: tx.blockTimeMs }),
            ...(tx.feePaid === undefined ? {} : { feePaid: tx.feePaid }),
            timingsMs: { sync: tSynced - t0, ...tx.timingsMs, total: done - t0 },
          };
        } catch (err) {
          const e = classify(err, where());
          // Someone recorded the same commitment first (or a retry raced us):
          // the contract says "already notarized". That is the outcome the
          // caller wanted; it looks the transaction up itself.
          if (e.extra.alreadyNotarized === true) return { alreadyNotarized: true };
          if (e.kind === 'TX_FAILED' && (await lookup().catch(() => false)) === true) return { alreadyNotarized: true };
          throw e;
        }
      });
    },

    deploy(params) {
      noOtherKeys(asObject(params), []);
      const c = ready();
      if (!c.allowDeploy) throw rpcError('NOT_ALLOWED', `deploy is for development; not allowed on ${c.networkId}`);
      return serial(async () => {
        await synced(c);
        const s = await backend.status();
        if (s.dust === 0n) throw rpcError('NO_DUST', 'no DUST to pay the fee: call registerDust first');
        await proofServer(c);
        try {
          const r = await backend.deploy();
          c.contractAddress = r.contractAddress;
          log(`deployed notary contract ${r.contractAddress} in block ${r.blockHeight}`);
          return {
            contractAddress: r.contractAddress,
            txHash: r.txHash,
            txId: r.txId,
            blockHeight: r.blockHeight,
            ...(r.blockTimeMs === undefined ? {} : { blockTimeMs: r.blockTimeMs }),
            ...(r.feePaid === undefined ? {} : { feePaid: r.feePaid }),
            ...(r.timingsMs === undefined ? {} : { timingsMs: r.timingsMs }),
          };
        } catch (err) {
          throw classify(err, where());
        }
      });
    },

    async shutdown(params) {
      noOtherKeys(asObject(params), []);
      // Answer first; main.ts stops the backend and exits after writing it.
      void close().catch((err) => log(`shutdown: ${err instanceof Error ? err.message : String(err)}`));
      return { ok: true };
    },
  };

  return { handlers, closed, close };
}

export { RpcError };
