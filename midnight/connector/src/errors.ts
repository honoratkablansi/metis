// Turning whatever went wrong into a stable failure code and a sentence.
//
// midnight-js wraps a wallet's rejection in ProviderFailedError and drops the
// connector's `code` (midnight-js-dapp-connector-proof-provider 5.0.1 says so),
// so the page remembers the last error the wallet itself threw
// (`trackWalletErrors`) and classifies that first.

import type { APIError, ConnectedAPI } from '@midnightntwrk/dapp-connector-api';
import { type FailureCode, PageError } from './metis.js';

export function isApiError(e: unknown): e is APIError {
  return typeof e === 'object' && e !== null && (e as { type?: unknown }).type === 'DAppConnectorAPIError';
}

/** A wallet that remembers the last error any of its methods threw. */
export function trackWalletErrors(api: ConnectedAPI): { api: ConnectedAPI; lastError: () => unknown } {
  let last: unknown;
  const tracked = new Proxy(api, {
    get(target, prop, receiver) {
      const v = Reflect.get(target, prop, receiver) as unknown;
      if (typeof v !== 'function') return v;
      return (...args: unknown[]) => {
        try {
          const r = (v as (...a: unknown[]) => unknown).apply(target, args);
          if (r instanceof Promise) {
            return r.catch((e: unknown) => {
              last = e;
              throw e;
            });
          }
          return r;
        } catch (e) {
          last = e;
          throw e;
        }
      };
    },
  });
  return { api: tracked, lastError: () => last };
}

function messageOf(e: unknown): string {
  if (e instanceof Error) return e.message;
  if (typeof e === 'string') return e;
  try {
    return JSON.stringify(e);
  } catch {
    return String(e);
  }
}

/** The whole `cause` chain's messages, for matching. */
function chainText(e: unknown): string {
  const parts: string[] = [];
  let cur: unknown = e;
  for (let i = 0; i < 8 && cur !== undefined && cur !== null; i++) {
    parts.push(messageOf(cur));
    cur = (cur as { cause?: unknown }).cause;
  }
  return parts.join(' | ');
}

function fromApiError(e: APIError): { code: FailureCode; message: string } {
  const reason = e.reason || e.message;
  switch (e.code) {
    case 'Rejected':
    case 'PermissionRejected':
      return { code: 'REJECTED', message: `The wallet declined: ${reason}` };
    case 'InsufficientFunds':
      return { code: 'NO_FUNDS', message: `The wallet can't pay the fee: ${reason}` };
    case 'Disconnected':
      return { code: 'DISCONNECTED', message: `The wallet disconnected: ${reason}` };
    default:
      return { code: 'WALLET_ERROR', message: `The wallet failed (${e.code}): ${reason}` };
  }
}

/**
 * `{code, message}` for a failure. `walletError` is the last error the wallet
 * threw during this attempt, if any.
 */
export function classify(e: unknown, walletError?: unknown): { code: FailureCode; message: string } {
  if (e instanceof PageError) return { code: e.code, message: e.message };
  if (isApiError(e)) return fromApiError(e);
  if (isApiError(walletError)) return fromApiError(walletError);
  const text = chainText(e);
  if (/already notarized/i.test(text)) {
    return { code: 'ALREADY_NOTARIZED', message: 'This commitment is already in the notary contract.' };
  }
  if (/network id mismatch|wrong network|network.*mismatch/i.test(text)) {
    return { code: 'WRONG_NETWORK', message: `The wallet is on another network: ${messageOf(e)}` };
  }
  if (/insufficient|not enough|no dust|InsufficientFunds/i.test(text)) {
    return { code: 'NO_FUNDS', message: `The wallet can't pay the fee: ${messageOf(e)}` };
  }
  if (/failed to fetch|networkerror|load failed|websocket|ECONNREFUSED/i.test(text)) {
    return { code: 'NETWORK', message: `A network request failed: ${messageOf(e)}` };
  }
  if (walletError !== undefined) {
    return { code: 'WALLET_ERROR', message: `The wallet failed: ${messageOf(walletError)}` };
  }
  return { code: 'INTERNAL', message: messageOf(e) };
}
