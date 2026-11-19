// Error objects the sidecar answers with. `code` is the JSON-RPC number;
// `data.code` is a stable name Metis matches on. Both are part of the
// protocol (docs/NOTARIZE.md §4): add new ones, never renumber.

export const ErrorCodes = {
  // JSON-RPC 2.0
  PARSE_ERROR: -32700,
  INVALID_REQUEST: -32600,
  METHOD_NOT_FOUND: -32601,
  INVALID_PARAMS: -32602,
  INTERNAL: -32603,
  // Sidecar
  NOT_INITIALIZED: -32001,
  ALREADY_INITIALIZED: -32002,
  NOT_SYNCED: -32010,
  NO_FUNDS: -32011,
  NO_DUST: -32012,
  PROOF_SERVER_DOWN: -32013,
  NETWORK: -32014,
  NO_CONTRACT: -32015,
  TX_FAILED: -32016,
  NOT_ALLOWED: -32017,
  SHUTTING_DOWN: -32018,
  PARAMS_UNAVAILABLE: -32019,
} as const;

export type ErrorName = keyof typeof ErrorCodes;

export type RpcErrorObject = {
  code: number;
  message: string;
  data: { code: ErrorName; [k: string]: unknown };
};

export class RpcError extends Error {
  constructor(
    readonly kind: ErrorName,
    message: string,
    readonly extra: Record<string, unknown> = {},
  ) {
    super(message);
  }

  toObject(): RpcErrorObject {
    return { code: ErrorCodes[this.kind], message: this.message, data: { code: this.kind, ...this.extra } };
  }
}

export const rpcError = (name: ErrorName, message: string, extra?: Record<string, unknown>) =>
  new RpcError(name, message, extra);

/** All text of an error and its causes, for matching. */
export function errorText(err: unknown, depth = 0): string {
  if (depth > 5 || err === null || err === undefined) return '';
  if (typeof err === 'string') return err;
  if (typeof err !== 'object') return String(err);
  const e = err as { message?: unknown; code?: unknown; name?: unknown; _tag?: unknown; cause?: unknown };
  // A plain "Error" name says nothing; specific ones (TxFailedError, _tag) help matching.
  const name = e.name === 'Error' ? undefined : e.name;
  const parts = [name, e._tag, e.code, e.message].filter((p) => typeof p === 'string' || typeof p === 'number');
  return [parts.join(' '), errorText(e.cause, depth + 1)].filter(Boolean).join(' | ');
}

/**
 * Turn an error from the wallet SDK or midnight-js into one of ours. The
 * libraries' messages aren't a stable interface, so this matches loosely and
 * falls back to INTERNAL with the original text.
 */
export function classify(err: unknown, where: { proofServer?: string; node?: string; indexer?: string } = {}): RpcError {
  if (err instanceof RpcError) return err;
  const text = errorText(err);
  const low = text.toLowerCase();
  if (low.includes('already notarized')) {
    return rpcError('TX_FAILED', 'the contract rejected the commitment: already notarized', { alreadyNotarized: true });
  }
  // In-process proving: Midnight's parameters were neither cached nor downloadable.
  if (low.includes('provingparamserror')) {
    return rpcError(
      'PARAMS_UNAVAILABLE',
      `the proving parameters aren't cached and couldn't be downloaded: ${text}. Connect to the internet once (they are cached), or fill the cache (MIDNIGHT_PP)`,
    );
  }
  const mentions = (url?: string) => {
    if (!url) return false;
    try {
      return low.includes(new URL(url).host.toLowerCase());
    } catch {
      return false;
    }
  };
  const connectionTrouble = /econnrefused|econnreset|enotfound|etimedout|fetch failed|socket hang up|network error|connectionerror|websocket/.test(
    low,
  );
  if (mentions(where.proofServer) || (/prov(e|ing|er)|proof server/.test(low) && connectionTrouble)) {
    return rpcError('PROOF_SERVER_DOWN', `the proof server didn't answer: ${text}`);
  }
  if (/insufficient|not enough|balance/.test(low) && /dust|fee/.test(low)) {
    return rpcError('NO_DUST', `not enough DUST to pay the fee: ${text}`);
  }
  if (connectionTrouble || mentions(where.node) || mentions(where.indexer)) {
    return rpcError('NETWORK', `network trouble: ${text}`);
  }
  if (/txfailed|tx_failed|failed entirely|failed fallible|segment.*fail/.test(low)) {
    return rpcError('TX_FAILED', `the transaction failed on-chain: ${text}`);
  }
  return rpcError('INTERNAL', text || 'unknown error');
}
