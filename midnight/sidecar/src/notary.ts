// The notary contract through midnight-js 5.0.1: providers, deploy,
// membership check and the `notarize` call.

import { hkdfSync } from 'node:crypto';
import { join } from 'node:path';
import { pathToFileURL } from 'node:url';
import { WebSocket } from 'ws';
import { Either } from 'effect';
import * as Rx from 'rxjs';
import { deployContract, submitCallTx } from '@midnight-ntwrk/midnight-js-contracts';
import {
  createMidnightProviderFromHandlers,
  createWalletProviderFromHandlers,
  type MidnightProviders,
} from '@midnight-ntwrk/midnight-js-types';
import { createMidnightProviders, validatePassword } from '@midnight-ntwrk/midnight-js-utils';
import { indexerPublicDataProvider } from '@midnight-ntwrk/midnight-js-indexer-public-data-provider';
import { httpClientProofProvider } from '@midnight-ntwrk/midnight-js-http-client-proof-provider';
import { levelPrivateStateProvider } from '@midnight-ntwrk/midnight-js-level-private-state-provider';
import { NodeZkConfigProvider } from '@midnight-ntwrk/midnight-js-node-zk-config-provider';
import { CompiledContract } from '@midnight-ntwrk/midnight-js-protocol/v9/compact-js';
import { ContractState } from '@midnight-ntwrk/midnight-js-protocol/v9/compact-runtime';
import { ProtocolVersion, WalletTransaction, DefaultForkSchedule } from '@midnightntwrk/wallet-sdk';
import * as WalletLedger9 from '@midnightntwrk/wallet-sdk/ledger/v9';
import type { Endpoints, Wallet } from './wallet.js';

const CIRCUIT = 'notarize';
const TTL_SECONDS = 3600;

/** The compiled contract module (`managed/notary/contract/index.js`). */
export type NotaryModule = {
  Contract: new (witnesses: object) => unknown;
  ledger: (state: unknown) => { commitments: { member(c: Uint8Array): boolean }; count: bigint };
};

export type Notary = {
  module: NotaryModule;
  compiled: unknown;
  artifactsDir: string;
};

/** Load the compiled contract from `artifactsDir` (has contract/, keys/, zkir/, compiler/). */
export async function loadNotary(artifactsDir: string): Promise<Notary> {
  const url = pathToFileURL(join(artifactsDir, 'contract', 'index.js')).href;
  const module = (await import(url)) as NotaryModule;
  const compiled = CompiledContract.make('metis-notary', module.Contract as never).pipe(
    CompiledContract.withVacantWitnesses,
    CompiledContract.withCompiledFileAssets(artifactsDir as never),
  );
  return { module, compiled, artifactsDir };
}

/**
 * A password for the encrypted private-state store, derived from the seed so
 * nothing else has to be kept. midnight-js insists on a strength policy;
 * derived candidates are tried until one passes (the first almost always does).
 */
export function storePassword(seed: Uint8Array): string {
  for (let i = 0; i < 100; i++) {
    const key = Buffer.from(
      hkdfSync('sha256', seed, Buffer.from('metis-sidecar'), Buffer.from(`private-state-password:${i}`), 24),
    );
    const candidate = `Mt-${key.toString('base64url')}`;
    try {
      validatePassword(candidate);
      return candidate;
    } catch {
      // try the next one
    }
  }
  throw new Error('could not derive a private-state password');
}

/** Called just before a transaction is handed to the node (set around one call). */
export type SubmitListener = { current: ((tx: { txHash: string; txId: string }) => void) | null };

/** The wallet as midnight-js's WalletProvider and MidnightProvider (ledger-v9 only). */
function walletProviders(w: Wallet, onSubmit: SubmitListener) {
  const activeVersion = async () => (await Rx.firstValueFrom(w.facade.state())).activeProtocolVersion;
  const adopt = async (stage: 'Unbound' | 'Finalized', bytes: Uint8Array) => {
    const binding = stage === 'Unbound' ? 'pre-binding' : 'binding';
    const tx = WalletLedger9.Transaction.deserialize('signature', 'proof', binding, bytes);
    return WalletTransaction.adopt(stage, tx as never, await activeVersion());
  };
  const walletProvider = createWalletProviderFromHandlers({
    v8: undefined,
    v9: async (tx, ttl) => {
      const recipe = await w.facade.balanceUnboundTransaction(
        (await adopt('Unbound', tx.serialize())) as never,
        { ttl: ttl ?? new Date(Date.now() + TTL_SECONDS * 1000) },
      );
      const signed = await w.facade.signRecipe(recipe, (payload) => w.keystore.signDataAsync(payload));
      const finalized = await w.facade.finalizeRecipe(signed);
      const epoch = ProtocolVersion.epochOf(await activeVersion(), DefaultForkSchedule.v9);
      const unwrapped = WalletTransaction.unwrapWithin(finalized, epoch);
      if (Either.isLeft(unwrapped)) throw unwrapped.left;
      return (unwrapped.right as { serialize(): Uint8Array }).serialize();
    },
    getCoinPublicKey: () => w.zswapKeys.coinPublicKey,
    getEncryptionPublicKey: () => w.zswapKeys.encryptionPublicKey,
  });
  const midnightProvider = createMidnightProviderFromHandlers({
    v8: undefined,
    v9: async (tx) => {
      const bytes = tx.serialize();
      // Report the hash before handing the transaction over: if Metis or the
      // sidecar stops while it is in flight, Metis can still look it up.
      try {
        const ledgerTx = WalletLedger9.Transaction.deserialize('signature', 'proof', 'binding', bytes);
        onSubmit.current?.({ txHash: ledgerTx.transactionHash(), txId: ledgerTx.identifiers()[0] ?? '' });
      } catch {
        // A listener's failure must not fail the submission.
      }
      return w.facade.submitTransaction((await adopt('Finalized', bytes)) as never);
    },
  });
  return { walletProvider, midnightProvider };
}

/**
 * Where a transaction's time goes, measured around the providers midnight-js
 * calls: proving the contract call (proof server), balancing (the wallet adds
 * DUST for the fee, which needs another proof), then submission until the
 * transaction is in a block.
 */
export type Timings = { proveMs: number; balanceMs: number; submittedAt: number | null };

const newTimings = (): Timings => ({ proveMs: 0, balanceMs: 0, submittedAt: null });

/** `target` with `method` timed. A Proxy, so private fields and brands still work. */
function timed<T extends object>(target: T, method: string, before: () => void, after: (ms: number) => void): T {
  return new Proxy(target, {
    get(t, prop) {
      const v = Reflect.get(t, prop, t) as unknown;
      if (typeof v !== 'function') return v;
      if (prop !== method) return v.bind(t);
      return async (...args: unknown[]) => {
        const start = Date.now();
        before();
        try {
          return await (v as (...a: unknown[]) => Promise<unknown>).apply(t, args);
        } finally {
          after(Date.now() - start);
        }
      };
    },
  });
}

export type Providers = { providers: MidnightProviders; timings: Timings; onSubmit: SubmitListener };

export function makeProviders(
  ep: Endpoints,
  w: Wallet,
  notary: Notary,
  dataDir: string,
  seed: Uint8Array,
): Providers {
  const zkConfigProvider = new NodeZkConfigProvider<typeof CIRCUIT>(notary.artifactsDir);
  const password = storePassword(seed);
  const timings = newTimings();
  const onSubmit: SubmitListener = { current: null };
  const { walletProvider, midnightProvider } = walletProviders(w, onSubmit);
  const nothing = () => {};
  const providers = createMidnightProviders({
    privateStateProvider: levelPrivateStateProvider({
      midnightDbName: join(dataDir, 'midnight-level-db'),
      privateStoragePasswordProvider: () => password,
      accountId: w.zswapKeys.coinPublicKey,
    }),
    publicDataProvider: indexerPublicDataProvider({
      queryURL: ep.indexerHttp,
      subscriptionURL: ep.indexerWs,
      webSocket: WebSocket as never,
    }),
    zkConfigProvider,
    proofProvider: timed(httpClientProofProvider({ url: ep.proofServer, zkConfigProvider }), 'proveTx', nothing, (ms) => {
      timings.proveMs += ms;
    }),
    walletProvider: timed(walletProvider, 'balanceTx', nothing, (ms) => {
      timings.balanceMs += ms;
    }),
    midnightProvider: timed(
      midnightProvider,
      'submitTx',
      () => {
        timings.submittedAt ??= Date.now();
      },
      nothing,
    ),
    config: { networkId: ep.networkId, ttlSeconds: TTL_SECONDS },
  });
  return { providers, timings, onSubmit };
}

/** Whether `commitment` is in the contract's `commitments` set right now. `null`: no such contract. */
export async function isNotarized(
  { providers }: Providers,
  notary: Notary,
  contractAddress: string,
  commitment: Uint8Array,
): Promise<boolean | null> {
  const read = await providers.publicDataProvider.queryContractState(contractAddress);
  if (read === null) return null;
  const state = read.contractState.deserialize({ v9: ContractState }) as ContractState;
  return notary.module.ledger(state.data).commitments.member(commitment);
}

export type TxResult = {
  txHash: string;
  txId: string;
  blockHeight: number;
  blockTimeMs: number | undefined;
  /** Fee paid, in DUST's smallest unit (SPECK), as the indexer reports it. */
  feePaid: string | undefined;
  /** prove: proving the call; balance: adding the fee (DUST proof included); inclusion: submitted until in a block. */
  timingsMs: { prove: number; balance: number; inclusion: number };
};

/** Run `f` with fresh timings and report them. */
async function measured<T extends TxPublic>(p: Providers, f: () => Promise<T>): Promise<TxResult & { pub: T }> {
  Object.assign(p.timings, newTimings());
  const pub = await f();
  const t = p.timings;
  return {
    ...txResult(pub),
    timingsMs: { prove: t.proveMs, balance: t.balanceMs, inclusion: t.submittedAt === null ? 0 : Date.now() - t.submittedAt },
    pub,
  };
}

/** Submit `notarize(commitment)` and wait until it is in a block. */
export async function notarize(
  p: Providers,
  notary: Notary,
  contractAddress: string,
  commitment: Uint8Array,
  onSubmitted?: (tx: { txHash: string; txId: string }) => void,
): Promise<TxResult> {
  p.onSubmit.current = onSubmitted ?? null;
  try {
    const { pub: _, ...result } = await measured(p, async () => {
      const r = await submitCallTx(p.providers as never, {
        compiledContract: notary.compiled,
        contractAddress,
        circuitId: CIRCUIT,
        args: [commitment],
      } as never);
      return (r as { public: TxPublic }).public;
    });
    return result;
  } finally {
    p.onSubmit.current = null;
  }
}

/** Deploy a fresh notary contract (development). */
export async function deploy(p: Providers, notary: Notary): Promise<TxResult & { contractAddress: string }> {
  const { pub, ...result } = await measured(p, async () => {
    const deployed = await deployContract(p.providers as never, { compiledContract: notary.compiled } as never);
    return (deployed as { deployTxData: { public: TxPublic & { contractAddress: string } } }).deployTxData.public;
  });
  return { ...result, contractAddress: pub.contractAddress };
}

type TxPublic = {
  txHash: string;
  txId: string;
  blockHeight: number;
  blockTimestamp?: number;
  fees?: { paidFees?: string };
};

function txResult(pub: TxPublic): Omit<TxResult, 'timingsMs'> {
  return {
    txHash: pub.txHash,
    txId: pub.txId,
    blockHeight: pub.blockHeight,
    blockTimeMs: normalizeTimeMs(pub.blockTimestamp),
    feePaid: pub.fees?.paidFees,
  };
}

/**
 * The indexer documents block timestamps as UNIX seconds but sends
 * milliseconds (NOTARIZE.md §4). Accept both, like the Rust verifier does.
 */
export function normalizeTimeMs(raw: number | undefined): number | undefined {
  if (raw === undefined || !Number.isFinite(raw) || raw <= 0) return undefined;
  const MIN_MS = 1_577_836_800_000; // 2020-01-01
  const MAX_MS = 7_258_118_400_000; // 2200-01-01
  if (raw >= MIN_MS && raw < MAX_MS) return raw;
  if (raw * 1000 >= MIN_MS && raw * 1000 < MAX_MS) return raw * 1000;
  return undefined;
}
