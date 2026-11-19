import { describe, expect, it } from 'vitest';
import { handleLine, LineSplitter, MAX_LINE_BYTES, parseLine } from '../src/rpc.js';
import { classify, ErrorCodes, rpcError } from '../src/errors.js';

const handlers = {
  echo: async (params: unknown) => params,
  big: async () => ({ n: 12345678901234567890n }),
  known: async () => {
    throw rpcError('NO_DUST', 'no DUST');
  },
  boom: async () => {
    throw new Error('kaput');
  },
  nothing: async () => undefined,
};

const call = async (line: string) => {
  const out = await handleLine(line, handlers);
  return out === null ? null : JSON.parse(out);
};

describe('framing', () => {
  it('answers a request with the same id', async () => {
    expect(await call('{"jsonrpc":"2.0","id":7,"method":"echo","params":{"a":1}}')).toEqual({
      jsonrpc: '2.0',
      id: 7,
      result: { a: 1 },
    });
    expect(await call('{"jsonrpc":"2.0","id":"x","method":"echo"}')).toEqual({ jsonrpc: '2.0', id: 'x', result: {} });
    expect(await call('{"jsonrpc":"2.0","id":null,"method":"nothing"}')).toEqual({ jsonrpc: '2.0', id: null, result: null });
  });

  it('writes bigints as decimal strings', async () => {
    expect((await call('{"jsonrpc":"2.0","id":1,"method":"big"}')).result).toEqual({ n: '12345678901234567890' });
  });

  it('does not answer notifications, even failing ones', async () => {
    expect(await call('{"jsonrpc":"2.0","method":"echo"}')).toBeNull();
    expect(await call('{"jsonrpc":"2.0","method":"boom"}')).toBeNull();
    expect(await call('   ')).toBeNull();
  });

  it('rejects malformed input with JSON-RPC errors', async () => {
    const err = async (line: string) => (await call(line)).error;
    expect(await err('{nope')).toMatchObject({ code: ErrorCodes.PARSE_ERROR, data: { code: 'PARSE_ERROR' } });
    expect(await err('[{"jsonrpc":"2.0","id":1,"method":"echo"}]')).toMatchObject({ code: ErrorCodes.INVALID_REQUEST });
    expect(await err('42')).toMatchObject({ code: ErrorCodes.INVALID_REQUEST });
    expect(await err('{"id":1,"method":"echo"}')).toMatchObject({ code: ErrorCodes.INVALID_REQUEST });
    expect(await err('{"jsonrpc":"2.0","id":1}')).toMatchObject({ code: ErrorCodes.INVALID_REQUEST });
    expect(await err('{"jsonrpc":"2.0","id":1,"method":"echo","params":3}')).toMatchObject({
      code: ErrorCodes.INVALID_REQUEST,
    });
    expect(await err('{"jsonrpc":"2.0","id":{},"method":"echo"}')).toMatchObject({ code: ErrorCodes.INVALID_REQUEST });
    // The id is echoed when it is usable.
    expect((await call('{"jsonrpc":"1.0","id":5,"method":"echo"}')).id).toBe(5);
  });

  it('reports unknown methods, without matching inherited properties', async () => {
    for (const method of ['nope', 'toString', '__proto__', 'constructor']) {
      expect((await call(JSON.stringify({ jsonrpc: '2.0', id: 1, method }))).error).toMatchObject({
        code: ErrorCodes.METHOD_NOT_FOUND,
      });
    }
  });

  it('turns handler failures into error responses', async () => {
    expect((await call('{"jsonrpc":"2.0","id":1,"method":"known"}')).error).toEqual({
      code: ErrorCodes.NO_DUST,
      message: 'no DUST',
      data: { code: 'NO_DUST' },
    });
    const seen: unknown[] = [];
    const out = JSON.parse((await handleLine('{"jsonrpc":"2.0","id":2,"method":"boom"}', handlers, (e) => seen.push(e)))!);
    expect(out.error).toMatchObject({ code: ErrorCodes.INTERNAL, message: 'kaput', data: { code: 'INTERNAL' } });
    expect(seen).toHaveLength(1);
  });

  it('refuses oversized lines', () => {
    const r = parseLine(`{"jsonrpc":"2.0","id":1,"method":"echo","params":{"x":"${'a'.repeat(MAX_LINE_BYTES)}"}}`);
    expect(r).toMatchObject({ error: { code: ErrorCodes.INVALID_REQUEST } });
  });
});

describe('LineSplitter', () => {
  it('splits chunks into lines, handles CRLF and a last line without newline', () => {
    const lines: string[] = [];
    const s = new LineSplitter((l) => lines.push(l));
    s.push('{"a":');
    s.push('1}\r\n{"b"');
    s.push(':2}\n\n{"c":3}');
    expect(lines).toEqual(['{"a":1}', '{"b":2}', '']);
    s.end();
    expect(lines).toEqual(['{"a":1}', '{"b":2}', '', '{"c":3}']);
  });

  it('answers an oversized line once and skips the rest of it', () => {
    const lines: string[] = [];
    const s = new LineSplitter((l) => lines.push(l));
    s.push('x'.repeat(MAX_LINE_BYTES + 1));
    s.push('more of the same line');
    s.push('tail\n{"ok":1}\n');
    expect(lines).toHaveLength(2);
    expect(lines[0]!.length).toBe(MAX_LINE_BYTES + 1);
    expect(lines[1]).toBe('{"ok":1}');
  });
});

describe('classify', () => {
  const where = { proofServer: 'http://127.0.0.1:16300', node: 'ws://127.0.0.1:19944', indexer: 'http://127.0.0.1:18088/api/v4/graphql' };

  it('maps library failures to stable codes', () => {
    expect(classify(new Error('failed assert: already notarized')).extra).toEqual({ alreadyNotarized: true });
    expect(classify(new Error('connect ECONNREFUSED 127.0.0.1:16300'), where).kind).toBe('PROOF_SERVER_DOWN');
    expect(classify(new Error('proving failed', { cause: new Error('fetch failed') }), where).kind).toBe('PROOF_SERVER_DOWN');
    expect(classify(new Error('connect ECONNREFUSED 127.0.0.1:19944'), where).kind).toBe('NETWORK');
    expect(classify(new Error('Insufficient DUST balance to pay fee'), where).kind).toBe('NO_DUST');
    expect(classify(Object.assign(new Error('tx failed'), { code: 'MIDNIGHT_JS_C_TX_FAILED' }), where).kind).toBe('TX_FAILED');
    expect(classify(new Error('weird'), where)).toMatchObject({ kind: 'INTERNAL', message: 'weird' });
    // In-process proving: a parameter download that failed, however deep the libraries wrapped it.
    const params = Object.assign(new Error("couldn't download https://srs.midnight.network/bls_midnight_2p8: fetch failed"), {
      name: 'ProvingParamsError',
    });
    const wrapped = new Error('Failed to prove transaction', { cause: new Error('ClientError', { cause: params }) });
    expect(classify(wrapped, where)).toMatchObject({ kind: 'PARAMS_UNAVAILABLE', message: expect.stringMatching(/MIDNIGHT_PP/) });
    expect(ErrorCodes.PARAMS_UNAVAILABLE).toBe(-32019);
    const known = rpcError('NO_CONTRACT', 'x');
    expect(classify(known)).toBe(known);
  });
});
