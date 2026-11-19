// Line-delimited JSON-RPC 2.0: one request per line in, one response per
// line out. No batches. Pure: the caller supplies the handlers and the writer.

import { RpcError, rpcError, type RpcErrorObject } from './errors.js';

export type Id = string | number | null;

export type Request = { id: Id; method: string; params: unknown; notification: boolean };

export type Response =
  | { jsonrpc: '2.0'; id: Id; result: unknown }
  | { jsonrpc: '2.0'; id: Id; error: RpcErrorObject };

/** A method: gets the raw params, returns the result or throws (RpcError for a known failure). */
export type Handler = (params: unknown) => Promise<unknown>;

/** Longest accepted line. A request is tiny; this only stops a runaway writer. */
export const MAX_LINE_BYTES = 1024 * 1024;

/** Parse one line. Returns the request or the error response to send. */
export function parseLine(line: string): Request | Response {
  const fail = (id: Id, err: RpcError): Response => ({ jsonrpc: '2.0', id, error: err.toObject() });
  if (Buffer.byteLength(line, 'utf8') > MAX_LINE_BYTES) {
    return fail(null, rpcError('INVALID_REQUEST', `request longer than ${MAX_LINE_BYTES} bytes`));
  }
  let msg: unknown;
  try {
    msg = JSON.parse(line);
  } catch {
    return fail(null, rpcError('PARSE_ERROR', 'not valid JSON'));
  }
  if (Array.isArray(msg)) return fail(null, rpcError('INVALID_REQUEST', 'batches are not supported'));
  if (typeof msg !== 'object' || msg === null) return fail(null, rpcError('INVALID_REQUEST', 'not a JSON object'));
  const m = msg as Record<string, unknown>;
  const hasId = 'id' in m;
  const id = m.id;
  const idOk = id === null || typeof id === 'string' || (typeof id === 'number' && Number.isFinite(id));
  const replyId: Id = hasId && idOk ? (id as Id) : null;
  if (hasId && !idOk) return fail(null, rpcError('INVALID_REQUEST', 'id must be a string, a number or null'));
  if (m.jsonrpc !== '2.0') return fail(replyId, rpcError('INVALID_REQUEST', 'jsonrpc must be "2.0"'));
  if (typeof m.method !== 'string' || m.method === '') {
    return fail(replyId, rpcError('INVALID_REQUEST', 'method must be a non-empty string'));
  }
  if ('params' in m && (typeof m.params !== 'object' || m.params === null)) {
    return fail(replyId, rpcError('INVALID_REQUEST', 'params must be an object or an array'));
  }
  return { id: replyId, method: m.method, params: m.params ?? {}, notification: !hasId };
}

const isResponse = (x: Request | Response): x is Response => 'jsonrpc' in x;

/**
 * Handle one line. Resolves to the response line to write (without the
 * newline), or `null` when nothing is to be written (a notification).
 */
export async function handleLine(
  line: string,
  handlers: Readonly<Record<string, Handler>>,
  onUnexpected: (err: unknown) => void = () => {},
): Promise<string | null> {
  if (line.trim() === '') return null;
  const parsed = parseLine(line);
  if (isResponse(parsed)) return JSON.stringify(parsed);
  const { id, method, params, notification } = parsed;
  let response: Response;
  const handler = Object.hasOwn(handlers, method) ? handlers[method] : undefined;
  if (!handler) {
    response = { jsonrpc: '2.0', id, error: rpcError('METHOD_NOT_FOUND', `no method ${JSON.stringify(method)}`).toObject() };
  } else {
    try {
      response = { jsonrpc: '2.0', id, result: (await handler(params)) ?? null };
    } catch (err) {
      if (!(err instanceof RpcError)) onUnexpected(err);
      const e = err instanceof RpcError ? err : rpcError('INTERNAL', err instanceof Error ? err.message : String(err));
      response = { jsonrpc: '2.0', id, error: e.toObject() };
    }
  }
  return notification ? null : JSON.stringify(response, bigintToString);
}

/** BigInts (balances) go out as decimal strings: JSON numbers would lose precision. */
export function bigintToString(_key: string, value: unknown): unknown {
  return typeof value === 'bigint' ? value.toString() : value;
}

/**
 * Split a byte stream into lines. Handles CRLF and a final line without a
 * newline (flushed by `end`).
 */
export class LineSplitter {
  private buf = '';
  /** Inside an oversized line that was already answered: drop up to the next newline. */
  private discarding = false;
  constructor(private readonly onLine: (line: string) => void) {}

  push(chunk: string): void {
    if (this.discarding) {
      const at = chunk.indexOf('\n');
      if (at < 0) return;
      this.discarding = false;
      chunk = chunk.slice(at + 1);
    }
    this.buf += chunk;
    let at: number;
    while ((at = this.buf.indexOf('\n')) >= 0) {
      const line = this.buf.slice(0, at).replace(/\r$/, '');
      this.buf = this.buf.slice(at + 1);
      this.onLine(line);
    }
    if (Buffer.byteLength(this.buf, 'utf8') > MAX_LINE_BYTES) {
      // Hand the oversized line over so it is answered, then drop the rest of it.
      const line = this.buf;
      this.buf = '';
      this.discarding = true;
      this.onLine(line);
    }
  }

  end(): void {
    if (this.buf !== '') {
      const line = this.buf.replace(/\r$/, '');
      this.buf = '';
      this.onLine(line);
    }
  }
}
