import { describe, expect, it, vi } from 'vitest';
import { handleLine } from '../src/rpc.js';
import { createService, parseInit, type Backend, type Config, type WalletStatus } from '../src/service.js';
import { ErrorCodes } from '../src/errors.js';

const SEED = '11'.repeat(32);
const C1 = 'ab'.repeat(32);
const CONTRACT = 'cd'.repeat(32);

const initParams = (extra: Record<string, unknown> = {}) => ({
  networkId: 'undeployed',
  nodeUrl: 'ws://127.0.0.1:19944',
  indexerUrl: 'http://127.0.0.1:18088/api/v4/graphql',
  proofServerUrl: 'http://127.0.0.1:16300',
  dataDir: '/tmp/x',
  contractAddress: CONTRACT,
  seed: SEED,
  ...extra,
});

/** A backend whose answers the test sets. */
function mockBackend(over: Partial<Backend> = {}) {
  const status: WalletStatus = { synced: true, night: 10n, dust: 5n, unregisteredNightUtxos: 0 };
  const calls: string[] = [];
  let seenSeed: Uint8Array | null = null;
  const backend: Backend = {
    start: vi.fn(async (_c: Config, seed: Uint8Array) => {
      seenSeed = Uint8Array.from(seed);
      return { address: 'mn_addr_test1' };
    }),
    status: vi.fn(async () => ({ ...status })),
    waitSynced: vi.fn(async () => {}),
    proofServerUp: vi.fn(async () => true),
    isNotarized: vi.fn(async () => false),
    notarize: vi.fn(async () => {
      calls.push('notarize');
      return { txHash: 'aa', txId: 'bb', blockHeight: 42, blockTimeMs: 1_795_000_000_000 };
    }),
    registerDust: vi.fn(async () => ({ txId: 'dd', utxos: 2 })),
    deploy: vi.fn(async () => ({ txHash: 'ee', txId: 'ff', blockHeight: 7, contractAddress: '99'.repeat(32) })),
    stop: vi.fn(async () => {}),
    ...over,
  };
  return { backend, status, calls, seed: () => seenSeed };
}

async function session(backend: Backend, init: Record<string, unknown> | null = initParams()) {
  const logs: string[] = [];
  const svc = createService(backend, (m) => logs.push(m));
  let id = 0;
  const rpc = async (method: string, params?: unknown) => {
    const line = JSON.stringify({ jsonrpc: '2.0', id: ++id, method, ...(params === undefined ? {} : { params }) });
    return JSON.parse((await handleLine(line, svc.handlers))!);
  };
  if (init) {
    const r = await rpc('init', init);
    expect(r.error).toBeUndefined();
  }
  return { rpc, svc, logs };
}

describe('init', () => {
  it('validates the config and never echoes the seed', () => {
    const { config, seed } = parseInit(initParams());
    expect(config).toMatchObject({
      networkId: 'undeployed',
      indexerWsUrl: 'ws://127.0.0.1:18088/api/v4/graphql/ws',
      allowDeploy: true,
      contractAddress: CONTRACT,
      faucetUrl: null,
    });
    expect(Buffer.from(seed).toString('hex')).toBe(SEED);
    expect(parseInit(initParams({ networkId: 'preview', contractAddress: '0x' + 'CD'.repeat(32) })).config).toMatchObject({
      allowDeploy: false,
      contractAddress: CONTRACT,
      faucetUrl: 'https://faucet.preview.midnight.network/',
    });
    expect(parseInit(initParams({ indexerUrl: 'https://i.example/api/v4/graphql/' })).config.indexerWsUrl).toBe(
      'wss://i.example/api/v4/graphql/ws',
    );

    const bad: Array<[Record<string, unknown>, RegExp]> = [
      [{ seed: 'zz' }, /seed must be 32 bytes/],
      [{ seed: '11'.repeat(31) }, /seed must be 32 bytes/],
      [{ seed: 7 }, /seed must be a hex string/],
      [{ nodeUrl: 'http://127.0.0.1:19944' }, /nodeUrl must start with ws:/],
      [{ indexerUrl: 'nope' }, /indexerUrl is not a URL/],
      [{ dataDir: '' }, /dataDir must be a non-empty string/],
      [{ networkId: 'Preview!' }, /networkId/],
      [{ contractAddress: 'xyz' }, /contractAddress/],
      [{ syncTimeoutMs: -1 }, /syncTimeoutMs/],
      [{ allowDeploy: 'yes' }, /allowDeploy/],
      [{ prover: 'wasm' }, /prover must be one of "inProcess", "http"/],
      [{ prover: 'http', proofServerUrl: undefined }, /proofServerUrl is required/],
      [{ prover: 'inProcess', proofServerUrl: 'ftp://x' }, /proofServerUrl must start with http:/],
      [{ prover: 'inProcess', paramsDir: '' }, /paramsDir must be a non-empty string/],
      [{ surprise: 1 }, /unknown parameter\(s\): surprise/],
    ];
    for (const [over, msg] of bad) {
      let thrown: unknown;
      try {
        parseInit(initParams(over));
      } catch (e) {
        thrown = e;
      }
      expect(thrown, JSON.stringify(over)).toMatchObject({ kind: 'INVALID_PARAMS', message: expect.stringMatching(msg) });
      expect(String((thrown as Error).message)).not.toContain(SEED);
    }
    expect(() => parseInit([])).toThrow(/params must be an object/);
  });

  it('starts once, wipes its copy of the seed, and gates every other method', async () => {
    const m = mockBackend();
    const { rpc, logs } = await session(m.backend, null);
    expect((await rpc('status')).error).toMatchObject({ code: ErrorCodes.NOT_INITIALIZED, data: { code: 'NOT_INITIALIZED' } });
    expect((await rpc('notarize', { commitment: C1 })).error.data.code).toBe('NOT_INITIALIZED');
    expect((await rpc('init', initParams())).result).toEqual({
      network: 'undeployed',
      address: 'mn_addr_test1',
      contractAddress: CONTRACT,
      prover: 'http',
    });
    expect(Buffer.from(m.seed()!).toString('hex')).toBe(SEED);
    expect((await rpc('init', initParams())).error.data.code).toBe('ALREADY_INITIALIZED');
    expect(logs.join('\n')).not.toContain(SEED);
  });

  it('prover: http by default, inProcess needs no proof server URL', () => {
    expect(parseInit(initParams()).config).toMatchObject({ prover: 'http', proofServerUrl: 'http://127.0.0.1:16300', paramsDir: null });
    expect(parseInit(initParams({ prover: 'inProcess', proofServerUrl: undefined })).config).toMatchObject({
      prover: 'inProcess',
      proofServerUrl: null,
      paramsDir: null,
    });
    // A proof server URL may stay in the file; in-process proving ignores it.
    expect(parseInit(initParams({ prover: 'inProcess', paramsDir: '/var/cache/zk' })).config).toMatchObject({
      prover: 'inProcess',
      proofServerUrl: 'http://127.0.0.1:16300',
      paramsDir: '/var/cache/zk',
    });
  });

  it('a failed start can be retried', async () => {
    let fail = true;
    const m = mockBackend({
      start: vi.fn(async () => {
        if (fail) throw new Error('connect ECONNREFUSED 127.0.0.1:19944');
        return { address: 'a' };
      }),
    });
    const { rpc } = await session(m.backend, null);
    expect((await rpc('init', initParams())).error.data.code).toBe('NETWORK');
    fail = false;
    expect((await rpc('init', initParams())).result.address).toBe('a');
  });
});

describe('notarize', () => {
  it('submits a new commitment and returns the block', async () => {
    const m = mockBackend();
    const { rpc } = await session(m.backend);
    const r = (await rpc('notarize', { commitment: C1 })).result;
    expect(r).toMatchObject({ txHash: 'aa', txId: 'bb', blockHeight: 42, blockTimeMs: 1_795_000_000_000 });
    expect(r.timingsMs).toEqual({ sync: expect.any(Number), total: expect.any(Number) });
    expect(m.backend.isNotarized).toHaveBeenCalledWith(CONTRACT, Uint8Array.from(Buffer.from(C1, 'hex')));
  });

  it('checks membership first and does not submit a known commitment', async () => {
    const m = mockBackend({ isNotarized: vi.fn(async () => true) });
    const { rpc } = await session(m.backend);
    expect((await rpc('notarize', { commitment: C1 })).result).toEqual({ alreadyNotarized: true });
    expect(m.calls).toEqual([]);
  });

  it("maps the contract's 'already notarized' failure to alreadyNotarized", async () => {
    const m = mockBackend({
      notarize: vi.fn(async () => {
        throw new Error('Unexpected error executing scoped transaction: failed assert: already notarized');
      }),
    });
    const { rpc } = await session(m.backend);
    expect((await rpc('notarize', { commitment: C1 })).result).toEqual({ alreadyNotarized: true });
  });

  it('a failed transaction is alreadyNotarized if the commitment turned up anyway', async () => {
    let member = false;
    const m = mockBackend({
      isNotarized: vi.fn(async () => member),
      notarize: vi.fn(async () => {
        member = true; // someone else's copy got in first
        throw Object.assign(new Error('call failed'), { code: 'MIDNIGHT_JS_C_TX_FAILED' });
      }),
    });
    const { rpc } = await session(m.backend);
    expect((await rpc('notarize', { commitment: C1 })).result).toEqual({ alreadyNotarized: true });
    member = false;
    m.backend.notarize = vi.fn(async () => {
      throw Object.assign(new Error('call failed'), { code: 'MIDNIGHT_JS_C_TX_FAILED' });
    });
    expect((await rpc('notarize', { commitment: C1 })).error.data.code).toBe('TX_FAILED');
  });

  it('validates the commitment', async () => {
    const { rpc } = await session(mockBackend().backend);
    for (const params of [{}, { commitment: 'ab' }, { commitment: 5 }, { commitment: 'zz'.repeat(32) }, { commitment: C1, x: 1 }]) {
      expect((await rpc('notarize', params)).error.code, JSON.stringify(params)).toBe(ErrorCodes.INVALID_PARAMS);
    }
    expect((await rpc('notarize', { commitment: '0x' + C1.toUpperCase() })).result.txHash).toBe('aa');
  });

  it('reports the precondition that is missing', async () => {
    const cases: Array<[Partial<Backend>, Record<string, unknown>, string]> = [
      [{}, { contractAddress: null }, 'NO_CONTRACT'],
      [{ isNotarized: vi.fn(async () => null) }, {}, 'NO_CONTRACT'],
      [{ waitSynced: vi.fn(async () => Promise.reject(new Error('timeout'))) }, {}, 'NOT_SYNCED'],
      [{ status: vi.fn(async () => ({ synced: true, night: 10n, dust: 0n, unregisteredNightUtxos: 1 })) }, {}, 'NO_DUST'],
      [{ status: vi.fn(async () => ({ synced: true, night: 0n, dust: 0n, unregisteredNightUtxos: 0 })) }, {}, 'NO_FUNDS'],
      [{ proofServerUp: vi.fn(async () => false) }, {}, 'PROOF_SERVER_DOWN'],
      [{ isNotarized: vi.fn(async () => Promise.reject(new Error('fetch failed'))) }, {}, 'NETWORK'],
      [{ notarize: vi.fn(async () => Promise.reject(new Error('connect ECONNREFUSED 127.0.0.1:16300'))) }, {}, 'PROOF_SERVER_DOWN'],
    ];
    for (const [over, init, code] of cases) {
      const m = mockBackend(over);
      const { rpc } = await session(m.backend, initParams(init));
      const r = await rpc('notarize', { commitment: C1 });
      expect(r.error?.data.code, code).toBe(code);
      expect(r.error.code).toBe(ErrorCodes[code as keyof typeof ErrorCodes]);
    }
  });

  it('sends one transaction at a time', async () => {
    let running = 0;
    let maxRunning = 0;
    const m = mockBackend({
      notarize: vi.fn(async () => {
        running++;
        maxRunning = Math.max(maxRunning, running);
        await new Promise((r) => setTimeout(r, 20));
        running--;
        return { txHash: 'aa', txId: 'bb', blockHeight: 1 };
      }),
    });
    const { rpc } = await session(m.backend);
    const results = await Promise.all([rpc('notarize', { commitment: C1 }), rpc('notarize', { commitment: 'ef'.repeat(32) }), rpc('registerDust', {})]);
    expect(results.every((r) => r.error === undefined)).toBe(true);
    expect(maxRunning).toBe(1);
  });
});

describe('other methods', () => {
  it('status and fundingInfo', async () => {
    const { rpc } = await session(mockBackend().backend, initParams({ networkId: 'preview' }));
    expect((await rpc('status')).result).toEqual({
      network: 'preview',
      address: 'mn_addr_test1',
      contractAddress: CONTRACT,
      synced: true,
      prover: 'http',
      proofServer: true,
      balances: { night: '10', dust: '5' },
      unregisteredNightUtxos: 0,
    });
    expect((await rpc('fundingInfo', {})).result).toEqual({
      network: 'preview',
      address: 'mn_addr_test1',
      faucetUrl: 'https://faucet.preview.midnight.network/',
    });
    expect((await rpc('status', { x: 1 })).error.code).toBe(ErrorCodes.INVALID_PARAMS);
  });

  it('inProcess never asks about a proof server', async () => {
    const m = mockBackend({ proofServerUp: vi.fn(async () => false) });
    const { rpc } = await session(m.backend, initParams({ prover: 'inProcess', proofServerUrl: 'http://127.0.0.1:1' }));
    expect((await rpc('status')).result).toMatchObject({ prover: 'inProcess', proofServer: null });
    expect((await rpc('notarize', { commitment: C1 })).result).toMatchObject({ txHash: 'aa', blockHeight: 42 });
    expect((await rpc('deploy')).result).toMatchObject({ contractAddress: '99'.repeat(32) });
    m.backend.status = vi.fn(async () => ({ synced: true, night: 10n, dust: 0n, unregisteredNightUtxos: 2 }));
    expect((await rpc('registerDust')).result).toEqual({ registered: 2, txId: 'dd' });
    expect(m.backend.proofServerUp).not.toHaveBeenCalled();
    // A connection failure while proving in process isn't blamed on the (unused) proof server URL.
    m.backend.status = vi.fn(async () => ({ synced: true, night: 10n, dust: 5n, unregisteredNightUtxos: 0 }));
    m.backend.notarize = vi.fn(async () => Promise.reject(new Error('connect ECONNREFUSED 127.0.0.1:1')));
    expect((await rpc('notarize', { commitment: 'ef'.repeat(32) })).error.data.code).toBe('NETWORK');
  });

  it('registerDust', async () => {
    const m = mockBackend();
    m.backend.status = vi.fn(async () => ({ synced: true, night: 10n, dust: 0n, unregisteredNightUtxos: 2 }));
    const { rpc } = await session(m.backend);
    expect((await rpc('registerDust')).result).toEqual({ registered: 2, txId: 'dd' });
    m.backend.status = vi.fn(async () => ({ synced: true, night: 10n, dust: 3n, unregisteredNightUtxos: 0 }));
    expect((await rpc('registerDust')).result).toEqual({ registered: 0, txId: null });
    m.backend.status = vi.fn(async () => ({ synced: true, night: 0n, dust: 0n, unregisteredNightUtxos: 0 }));
    expect((await rpc('registerDust')).error.data).toMatchObject({ code: 'NO_FUNDS', address: 'mn_addr_test1' });
  });

  it('deploy sets the contract for later calls, and is refused outside development', async () => {
    const m = mockBackend();
    const { rpc } = await session(m.backend, initParams({ contractAddress: null }));
    expect((await rpc('deploy')).result).toMatchObject({ contractAddress: '99'.repeat(32), blockHeight: 7 });
    await rpc('notarize', { commitment: C1 });
    expect(m.backend.isNotarized).toHaveBeenCalledWith('99'.repeat(32), expect.any(Uint8Array));

    const p = await session(mockBackend().backend, initParams({ networkId: 'preview' }));
    expect((await p.rpc('deploy')).error.data.code).toBe('NOT_ALLOWED');
  });

  it('shutdown answers, stops the backend once, then refuses work', async () => {
    const m = mockBackend();
    const { rpc, svc } = await session(m.backend);
    expect((await rpc('shutdown')).result).toEqual({ ok: true });
    await svc.closed;
    expect(m.backend.stop).toHaveBeenCalledTimes(1);
    expect((await rpc('status')).error.data.code).toBe('SHUTTING_DOWN');
    await svc.close();
    expect(m.backend.stop).toHaveBeenCalledTimes(1);
  });
});
