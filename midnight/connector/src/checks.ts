// Small checks the page makes, kept apart from the midnight-js code so they
// can be unit-tested without the ledger's WebAssembly.

import type { ConnectedAPI } from '@midnightntwrk/dapp-connector-api';
import { PageError } from './metis.js';

export function hexToBytes(hex: string): Uint8Array {
  const clean = hex.startsWith('0x') ? hex.slice(2) : hex;
  if (clean.length % 2 !== 0 || !/^[0-9a-f]*$/i.test(clean)) throw new PageError('INTERNAL', 'Metis sent malformed hex');
  return Uint8Array.from({ length: clean.length / 2 }, (_, i) => Number.parseInt(clean.slice(2 * i, 2 * i + 2), 16));
}

/** Checks the wallet is on the session's network. Throws WRONG_NETWORK otherwise. */
export async function checkNetwork(api: Pick<ConnectedAPI, 'getConfiguration'>, expected: string): Promise<void> {
  const { networkId } = await api.getConfiguration();
  if (networkId !== expected) {
    throw new PageError(
      'WRONG_NETWORK',
      `The wallet is connected to "${networkId}", but Metis notarizes on "${expected}". Switch the wallet's network and try again.`,
    );
  }
}
