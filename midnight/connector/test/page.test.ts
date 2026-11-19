import { describe, expect, it } from 'vitest';
import type { ConnectedAPI } from '@midnightntwrk/dapp-connector-api';
import { checkNetwork, hexToBytes } from '../src/checks.js';
import { classify, trackWalletErrors } from '../src/errors.js';
import { Metis, PageError } from '../src/metis.js';
import { discoverWallets, listWallets, safeIcon } from '../src/wallets.js';

const apiError = (code: string, reason: string) =>
  Object.assign(new Error(reason), { type: 'DAppConnectorAPIError', code, reason });

const initial = (over: Record<string, unknown> = {}) => ({
  name: 'Lace',
  rdns: 'io.lace.wallet',
  icon: 'data:image/png;base64,AAAA',
  apiVersion: '4.1.0',
  connect: async () => ({}),
  ...over,
});

describe('wallet discovery', () => {
  it('lists usable 4.x wallets, sorted, and says why others are skipped', () => {
    const { usable, skipped } = listWallets({
      'uuid-b': initial({ name: 'Zed Wallet' }),
      'uuid-a': initial(),
      'uuid-c': initial({ name: 'Old', apiVersion: '3.0.0' }),
      'uuid-d': { name: 'Broken' },
      'uuid-e': 42,
    });
    expect(usable.map((w) => [w.id, w.name])).toEqual([
      ['uuid-a', 'Lace'],
      ['uuid-b', 'Zed Wallet'],
    ]);
    expect(skipped).toEqual(['Old: DApp Connector API 3.0.0 (this page needs 4.x)', 'Broken: no connect()']);
  });

  it('handles no window.midnight at all', () => {
    expect(listWallets(undefined)).toEqual({ usable: [], skipped: [] });
    expect(listWallets('x')).toEqual({ usable: [], skipped: [] });
  });

  it('waits for a wallet that injects late', async () => {
    let midnight: unknown;
    setTimeout(() => {
      midnight = { late: initial() };
    }, 30);
    const found = await discoverWallets(() => midnight, { waitMs: 1000, stepMs: 10 });
    expect(found.usable.map((w) => w.id)).toEqual(['late']);
    const none = await discoverWallets(() => undefined, { waitMs: 20, stepMs: 5 });
    expect(none.usable).toEqual([]);
  });

  it('only keeps image data URLs and https icons', () => {
    expect(safeIcon('data:image/svg+xml;base64,PHN2Zy8+')).toBeDefined();
    expect(safeIcon('https://example.com/i.png')).toBe('https://example.com/i.png');
    expect(safeIcon('javascript:alert(1)')).toBeUndefined();
    expect(safeIcon('data:text/html;base64,AAAA')).toBeUndefined();
    expect(safeIcon('http://example.com/i.png')).toBeUndefined();
    expect(safeIcon('not a url')).toBeUndefined();
  });
});

describe('failure classification', () => {
  it('maps DApp Connector error codes', () => {
    expect(classify(apiError('Rejected', 'user said no')).code).toBe('REJECTED');
    expect(classify(apiError('PermissionRejected', 'no')).code).toBe('REJECTED');
    expect(classify(apiError('InsufficientFunds', 'poor')).code).toBe('NO_FUNDS');
    expect(classify(apiError('Disconnected', 'gone')).code).toBe('DISCONNECTED');
    expect(classify(apiError('InternalError', 'boom'))).toEqual({ code: 'WALLET_ERROR', message: 'The wallet failed (InternalError): boom' });
  });

  it("prefers the wallet's own error over midnight-js's wrapper", () => {
    const wrapped = new Error('balanceTx rejected the transaction', { cause: new Error('Error: user said no') });
    expect(classify(wrapped, apiError('Rejected', 'user said no'))).toEqual({
      code: 'REJECTED',
      message: 'The wallet declined: user said no',
    });
  });

  it('recognises messages', () => {
    expect(classify(new Error('x', { cause: new Error('failed assert: already notarized') })).code).toBe('ALREADY_NOTARIZED');
    expect(classify(new Error("Network ID mismatch: expected 'preview', got 'undeployed'")).code).toBe('WRONG_NETWORK');
    expect(classify(new TypeError('Failed to fetch')).code).toBe('NETWORK');
    expect(classify(new Error('weird'))).toEqual({ code: 'INTERNAL', message: 'weird' });
    expect(classify(new Error('weird'), new Error('wallet broke')).code).toBe('WALLET_ERROR');
    expect(classify(new PageError('NO_CONTRACT', 'none'))).toEqual({ code: 'NO_CONTRACT', message: 'none' });
  });

  it('tracks the last error the wallet threw, sync or async', async () => {
    const api = {
      async balanceUnsealedTransaction() {
        throw apiError('Rejected', 'nope');
      },
      hintUsage() {
        throw new Error('sync');
      },
      async getConfiguration() {
        return { networkId: 'undeployed' };
      },
    } as unknown as ConnectedAPI;
    const t = trackWalletErrors(api);
    expect(t.lastError()).toBeUndefined();
    await expect(t.api.getConfiguration()).resolves.toEqual({ networkId: 'undeployed' });
    await expect(t.api.balanceUnsealedTransaction('00')).rejects.toThrow('nope');
    expect((t.lastError() as { code: string }).code).toBe('Rejected');
    expect(() => t.api.hintUsage([])).toThrow('sync');
    expect((t.lastError() as Error).message).toBe('sync');
  });
});

describe('checks', () => {
  it('refuses a wallet on another network', async () => {
    const on = (networkId: string) => ({ getConfiguration: async () => ({ networkId }) }) as Pick<ConnectedAPI, 'getConfiguration'>;
    await expect(checkNetwork(on('undeployed'), 'undeployed')).resolves.toBeUndefined();
    await expect(checkNetwork(on('preview'), 'undeployed')).rejects.toMatchObject({ code: 'WRONG_NETWORK' });
  });

  it('decodes hex', () => {
    expect([...hexToBytes('00ff10')]).toEqual([0, 255, 16]);
    expect([...hexToBytes('0x0a')]).toEqual([10]);
    expect(() => hexToBytes('abc')).toThrow(PageError);
    expect(() => hexToBytes('zz')).toThrow(PageError);
  });
});

describe('Metis client', () => {
  type Seen = { url: string; init: RequestInit | undefined };
  const fake = (status = 200, body = '{}') => {
    const seen: Seen[] = [];
    const fetchFn = async (url: string, init?: RequestInit) => {
      seen.push({ url, init });
      return new Response(body, { status, headers: { 'content-type': 'application/json' } });
    };
    return { seen, metis: new Metis('http://127.0.0.1:4000', 'tok', fetchFn) };
  };

  it('sends the token in a header and JSON bodies', async () => {
    const { seen, metis } = fake();
    await metis.submitting({ txHash: 'aa', txId: 'bb' });
    await metis.failed('REJECTED', 'no');
    metis.closed();
    await new Promise((r) => setTimeout(r, 0));
    expect(seen.map((s) => s.url)).toEqual([
      'http://127.0.0.1:4000/submitting',
      'http://127.0.0.1:4000/failed',
      'http://127.0.0.1:4000/closed',
    ]);
    for (const s of seen) {
      expect(s.init?.method).toBe('POST');
      expect((s.init?.headers as Record<string, string>)['X-Metis-Token']).toBe('tok');
      expect((s.init?.headers as Record<string, string>)['Content-Type']).toBe('application/json');
    }
    expect(JSON.parse(seen[1]?.init?.body as string)).toEqual({ code: 'REJECTED', message: 'no' });
    expect(seen[2]?.init?.keepalive).toBe(true);
  });

  it('reports a refusal with its status', async () => {
    const { metis } = fake(410, 'this notarization session is over');
    await expect(metis.done({ txHash: 'a', txId: 'b', blockHeight: 1 })).rejects.toThrow(
      'Metis refused /done (HTTP 410: this notarization session is over)',
    );
    await expect(metis.session()).rejects.toThrow('HTTP 410');
    // Progress reports never throw.
    await expect(metis.status('proving', 'x')).resolves.toBeUndefined();
  });
});
