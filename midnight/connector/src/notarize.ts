// The notarize call through a DApp Connector wallet, with midnight-js 5.0.1:
// the page builds and runs the circuit locally, the wallet proves it
// (getProvingProvider), balances it and pays the fee
// (balanceUnsealedTransaction), and submits it (submitTransaction).

import type { ConnectedAPI } from '@midnightntwrk/dapp-connector-api';
import { submitCallTx } from '@midnight-ntwrk/midnight-js-contracts';
import {
  dappConnectorNetwork,
  dappConnectorProofProvider,
  dappConnectorWalletProviders,
} from '@midnight-ntwrk/midnight-js-dapp-connector-proof-provider';
import { FetchZkConfigProvider } from '@midnight-ntwrk/midnight-js-fetch-zk-config-provider';
import { indexerPublicDataProvider } from '@midnight-ntwrk/midnight-js-indexer-public-data-provider';
import { CostModel, Transaction } from '@midnight-ntwrk/midnight-js-protocol/v9';
import { CompiledContract } from '@midnight-ntwrk/midnight-js-protocol/v9/compact-js';
import { ContractState } from '@midnight-ntwrk/midnight-js-protocol/v9/compact-runtime';
import {
  type FinalizedTx,
  type MidnightProvider,
  type ProofProvider,
  SucceedEntirely,
  type WalletProvider,
} from '@midnight-ntwrk/midnight-js-types';
import * as Notary from '../../contract/managed/notary/contract/index.js';
import { checkNetwork, hexToBytes } from './checks.js';
import { type Done, type Metis, PageError, type Session, type Submitting } from './metis.js';

const TTL_SECONDS = 3600;

/** SHA-256 of the compiled contract's `compiler/contract-manifest.json`, set at build time. */
declare const __NOTARY_MANIFEST_SHA256__: string | undefined;
const MANIFEST_SHA256 = typeof __NOTARY_MANIFEST_SHA256__ === 'string' ? __NOTARY_MANIFEST_SHA256__ : undefined;

export type Phase = 'connecting' | 'checking' | 'proving' | 'balancing' | 'submitting' | 'confirming';

export type Hooks = {
  /** A new step started. */
  phase(p: Phase, message: string): void;
  /** Called with the finished transaction before the wallet submits it. Must not throw unless submission should stop. */
  beforeSubmit(s: Submitting): Promise<void>;
};

/** The compiled notary contract, bundled into the page. Its ZK keys come from Metis. */
export const compiledNotary = CompiledContract.make('metis-notary', Notary.Contract as never).pipe(
  CompiledContract.withVacantWitnesses,
  // Only a label in the browser: keys and ZKIR come from the zkConfigProvider.
  CompiledContract.withCompiledFileAssets('notary' as never),
);

/** `target` with `method` reporting a phase when called. A Proxy, so private fields still work. */
function announcing<T extends object>(target: T, method: string, onCall: () => void): T {
  return new Proxy(target, {
    get(t, prop) {
      const v = Reflect.get(t, prop, t) as unknown;
      if (typeof v !== 'function') return v;
      if (prop !== method) return v.bind(t);
      return (...args: unknown[]) => {
        onCall();
        return (v as (...a: unknown[]) => unknown).apply(t, args);
      };
    },
  });
}

/**
 * Notarize `session.commitment` with the connected wallet. Resolves when the
 * transaction is in a block, as the wallet's indexer reports it.
 */
export async function notarize(api: ConnectedAPI, session: Session, metis: Metis, hooks: Hooks): Promise<Done> {
  hooks.phase('checking', 'Checking the wallet and the notary contract…');
  await checkNetwork(api, session.networkId);
  await api.hintUsage(['getConfiguration', 'getShieldedAddresses', 'getProvingProvider', 'balanceUnsealedTransaction', 'submitTransaction']);
  // The wallet's own services: the user may have chosen them for privacy.
  const network = await dappConnectorNetwork(api);
  const publicDataProvider = indexerPublicDataProvider({
    queryURL: network.indexer.queryURL,
    subscriptionURL: network.indexer.subscriptionURL,
  });
  const commitment = hexToBytes(session.commitment);

  const read = await publicDataProvider.queryContractState(session.contractAddress);
  if (read === null) {
    throw new PageError('NO_CONTRACT', `There is no contract ${session.contractAddress} on ${session.networkId} (asked the wallet's indexer).`);
  }
  const state = read.contractState.deserialize({ v9: ContractState }) as ContractState;
  if (Notary.ledger(state.data).commitments.member(commitment)) {
    throw new PageError('ALREADY_NOTARIZED', 'This commitment is already in the notary contract.');
  }

  // ZK keys and ZKIR from Metis (the compiled contract it ships), token attached.
  const zkConfigProvider = new FetchZkConfigProvider<'notarize'>(new URL('/zk/', metis.origin).href, {
    verify: 'require',
    ...(MANIFEST_SHA256 === undefined ? {} : { expectedManifestHash: MANIFEST_SHA256 }),
    fetchFunc: ((input: string, init?: RequestInit) =>
      fetch(input, { ...init, headers: { ...(init?.headers ?? {}), 'X-Metis-Token': metis.token } })) as never,
  });
  const proofProvider: ProofProvider = announcing(
    await dappConnectorProofProvider(api, zkConfigProvider, CostModel.initialCostModel()),
    'proveTx',
    () => hooks.phase('proving', 'The wallet is proving the transaction…'),
  );
  const wallet = await dappConnectorWalletProviders(api);
  const walletProvider: WalletProvider = announcing(wallet.walletProvider, 'balanceTx', () =>
    hooks.phase('balancing', 'The wallet is adding the fee. Confirm in the wallet if it asks.'),
  );
  const midnightProvider: MidnightProvider = {
    supportedEras: wallet.midnightProvider.supportedEras,
    submitTx: async (tx: FinalizedTx) => {
      const ledgerTx = tx.deserialize({ v9: Transaction }) as unknown as { transactionHash(): string; identifiers(): string[] };
      const txId = ledgerTx.identifiers()[0];
      if (txId === undefined) throw new PageError('TX_FAILED', 'The balanced transaction has no identifier.');
      await hooks.beforeSubmit({ txHash: ledgerTx.transactionHash(), txId });
      hooks.phase('submitting', 'The wallet is submitting the transaction…');
      const id = await wallet.midnightProvider.submitTx(tx);
      hooks.phase('confirming', 'Submitted. Waiting for a block…');
      return id;
    },
  };

  const result = await submitCallTx(
    {
      publicDataProvider,
      zkConfigProvider,
      proofProvider,
      walletProvider,
      midnightProvider,
      config: { networkId: session.networkId, ttlSeconds: TTL_SECONDS },
    } as never,
    {
      compiledContract: compiledNotary,
      contractAddress: session.contractAddress,
      circuitId: 'notarize',
      args: [commitment],
    } as never,
  );
  const pub = (result as { public: { txHash: string; txId: string; blockHeight: number; blockHash?: string; blockTimestamp?: number; status: string } }).public;
  if (pub.status !== SucceedEntirely) {
    throw new PageError('TX_FAILED', `The transaction was included but did not succeed (${pub.status}).`);
  }
  return {
    txHash: pub.txHash,
    txId: pub.txId,
    blockHeight: pub.blockHeight,
    ...(pub.blockHash === undefined ? {} : { blockHash: pub.blockHash }),
    ...(pub.blockTimestamp === undefined ? {} : { blockTimeMs: pub.blockTimestamp }),
  };
}
