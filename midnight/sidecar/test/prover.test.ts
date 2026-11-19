import { createHash } from 'node:crypto';
import { mkdtempSync, readFileSync, rmSync, writeFileSync, existsSync, readdirSync, mkdirSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { dirname, join } from 'node:path';
import { fileURLToPath, pathToFileURL } from 'node:url';
import { afterEach, describe, expect, it, vi } from 'vitest';
import {
  DEFAULT_PARAM_SOURCE,
  PARAMS,
  ProvingParamsError,
  V9_FILES,
  V9_GENERATION,
  cachedKeyMaterial,
  circuitK,
  paramSource,
  paramsCacheDir,
} from '../src/prover.js';

const sha = (b: Uint8Array) => createHash('sha256').update(b).digest('hex');
const bytes = (s: string) => new TextEncoder().encode(s);

// Fake host: every file is its own name's bytes.
const FILES: Record<string, string> = {};
for (const stem of ['dust/spend', 'zswap/spend', 'zswap/output', 'zswap/sign']) {
  for (const kind of ['prover', 'verifier', 'bzkir']) FILES[`${stem}.${kind}`] = sha(bytes(`${stem.replace('/', '/10/')}.${kind}`));
}
const PINS = { files: FILES, params: { 8: sha(bytes('bls_midnight_2p8')), 9: sha(bytes('bls_midnight_2p9')) } };

function fakeHost(over: (name: string) => Response | Promise<Response> | null = () => null) {
  const asked: string[] = [];
  const fetch = vi.fn(async (url: URL | string) => {
    const name = new URL(url).pathname.replace(/^\/keys\//, '');
    asked.push(name);
    return (await over(name)) ?? new Response(bytes(name));
  }) as unknown as typeof globalThis.fetch;
  return { fetch, asked };
}

const dirs: string[] = [];
const tempDir = () => {
  const d = mkdtempSync(join(tmpdir(), 'metis-params-'));
  dirs.push(d);
  return d;
};
afterEach(() => {
  for (const d of dirs.splice(0)) rmSync(d, { recursive: true, force: true });
});

describe('cache location', () => {
  it('follows the ledger: $MIDNIGHT_PP, then $XDG_CACHE_HOME, then ~/.cache', () => {
    const home = () => '/home/u';
    expect(paramsCacheDir({ MIDNIGHT_PP: '/pp', XDG_CACHE_HOME: '/xdg' }, home)).toBe('/pp');
    expect(paramsCacheDir({ XDG_CACHE_HOME: '/xdg' }, home)).toBe('/xdg/midnight/zk-params');
    expect(paramsCacheDir({}, home)).toBe('/home/u/.cache/midnight/zk-params');
    expect(paramsCacheDir({ MIDNIGHT_PP: '' }, home)).toBe('/home/u/.cache/midnight/zk-params');
    expect(paramSource({})).toBe(DEFAULT_PARAM_SOURCE);
    expect(paramSource({ MIDNIGHT_PARAM_SOURCE: 'http://mirror/' })).toBe('http://mirror/');
  });
});

describe('cachedKeyMaterial', () => {
  const opts = (dir: string, fetch: typeof globalThis.fetch, extra = {}) => ({
    dir,
    source: 'http://host.test/keys',
    fetch,
    pins: PINS,
    retryDelayMs: 1,
    ...extra,
  });

  it('downloads once, in the host layout, then reads the cache (also from a new process)', async () => {
    const dir = tempDir();
    const host = fakeHost();
    const km = cachedKeyMaterial(opts(dir, host.fetch));
    const dust = await km.lookupKey('midnight/dust/spend');
    expect(new TextDecoder().decode(dust!.ir)).toBe('dust/10/spend.bzkir');
    expect(new TextDecoder().decode(await km.getParams(8))).toBe('bls_midnight_2p8');
    await Promise.all([km.getParams(8), km.lookupKey('midnight/dust/spend')]);
    expect(host.asked.sort()).toEqual(['bls_midnight_2p8', 'dust/10/spend.bzkir', 'dust/10/spend.prover', 'dust/10/spend.verifier']);
    expect(km.stats()).toMatchObject({ downloads: 4, hits: 0 });
    expect(readFileSync(join(dir, 'dust', '10', 'spend.prover'), 'utf8')).toBe('dust/10/spend.prover');
    expect(readdirSync(join(dir, 'dust', '10')).some((f) => f.endsWith('.part'))).toBe(false);

    const offline = fakeHost(() => Promise.reject(new TypeError('fetch failed')));
    const again = cachedKeyMaterial(opts(dir, offline.fetch));
    await again.lookupKey('midnight/dust/spend');
    await again.getParams(8);
    expect(offline.asked).toEqual([]);
    expect(again.stats()).toMatchObject({ downloads: 0, hits: 4 });
  });

  it('answers undefined for a contract circuit, so another provider resolves it', async () => {
    const host = fakeHost();
    const km = cachedKeyMaterial(opts(tempDir(), host.fetch));
    expect(await km.lookupKey('notarize')).toBeUndefined();
    expect(host.asked).toEqual([]);
  });

  it('downloads a cached file again when it does not match its hash', async () => {
    const dir = tempDir();
    mkdirSync(dir, { recursive: true });
    writeFileSync(join(dir, 'bls_midnight_2p9'), 'corrupt');
    const host = fakeHost();
    const logs: string[] = [];
    const km = cachedKeyMaterial(opts(dir, host.fetch, { log: (m: string) => logs.push(m) }));
    expect(new TextDecoder().decode(await km.getParams(9))).toBe('bls_midnight_2p9');
    expect(host.asked).toEqual(['bls_midnight_2p9']);
    expect(readFileSync(join(dir, 'bls_midnight_2p9'), 'utf8')).toBe('bls_midnight_2p9');
    expect(logs.join('\n')).toMatch(/doesn't match its hash/);
  });

  it('refuses a download that does not match, and caches nothing', async () => {
    const dir = tempDir();
    const host = fakeHost((name) => (name === 'bls_midnight_2p8' ? new Response('evil') : null));
    const km = cachedKeyMaterial(opts(dir, host.fetch));
    await expect(km.getParams(8)).rejects.toMatchObject({ name: 'ProvingParamsError', message: expect.stringMatching(/hashes to/) });
    expect(existsSync(join(dir, 'bls_midnight_2p8'))).toBe(false);
  });

  it('retries what may pass, not what will not, and names the file when it gives up', async () => {
    let calls = 0;
    const flaky = fakeHost(() => (++calls < 3 ? new Response('busy', { status: 503 }) : null));
    expect(new TextDecoder().decode(await cachedKeyMaterial(opts(tempDir(), flaky.fetch)).getParams(8))).toBe('bls_midnight_2p8');
    expect(calls).toBe(3);

    const missing = fakeHost(() => new Response('no', { status: 404 }));
    await expect(cachedKeyMaterial(opts(tempDir(), missing.fetch)).getParams(8)).rejects.toThrow(/answered HTTP 404/);
    expect(missing.asked).toHaveLength(1);

    const offline = fakeHost(() => Promise.reject(new TypeError('fetch failed')));
    const km = cachedKeyMaterial(opts(tempDir(), offline.fetch, { attempts: 2 }));
    const err = await km.getParams(8).catch((e: unknown) => e);
    expect(err).toBeInstanceOf(ProvingParamsError);
    expect(err).toMatchObject({ file: 'bls_midnight_2p8', message: expect.stringMatching(/couldn't download http:\/\/host.test\/keys\/bls_midnight_2p8: fetch failed/) });
    expect(offline.asked).toHaveLength(2);
    // A failure isn't kept: the next request tries again.
    await km.getParams(8).catch(() => {});
    expect(offline.asked).toHaveLength(4);
    await expect(km.getParams(99)).rejects.toThrow(/no public parameters for k = 99/);
  });

  it('keeps going when the cache cannot be written', async () => {
    const dir = tempDir();
    writeFileSync(join(dir, 'dust'), 'a file where a directory should be');
    const logs: string[] = [];
    const km = cachedKeyMaterial(opts(dir, fakeHost().fetch, { log: (m: string) => logs.push(m) }));
    expect(await km.lookupKey('midnight/dust/spend')).toBeDefined();
    expect(logs.join('\n')).toMatch(/couldn't cache/);
  });
});

describe('pins', () => {
  it("match the wallet SDK's own ledger-v9 key material", async () => {
    // The SDK doesn't export V9KeyMaterial; load the module by path.
    const effect = fileURLToPath(import.meta.resolve('@midnightntwrk/wallet-sdk-prover-client/effect'));
    const sdk = (await import(pathToFileURL(join(dirname(effect), 'KeyMaterial.js')).href)) as {
      V9KeyMaterial: { generation: number; files: Record<string, string>; params: Record<number, string>; ledgerRelease: { version: string } };
    };
    expect(sdk.V9KeyMaterial.generation).toBe(V9_GENERATION);
    expect(V9_FILES).toEqual(sdk.V9KeyMaterial.files);
    expect(PARAMS).toEqual(sdk.V9KeyMaterial.params);
    const modules = join(import.meta.dirname, '..', 'node_modules');
    const ledger = JSON.parse(readFileSync(join(modules, '@midnightntwrk', 'ledger-v9', 'package.json'), 'utf8')) as { version: string };
    expect(sdk.V9KeyMaterial.ledgerRelease.version).toBe(ledger.version);
  });

  it('reads the size of the compiled notary circuit', async () => {
    const ir = readFileSync(join(import.meta.dirname, '..', '..', 'contract', 'managed', 'notary', 'zkir', 'notarize.bzkir'));
    expect(await circuitK(ir)).toBe(8);
  });
});

describe('prefetch', () => {
  it("fetches the DUST spend circuit and the parameters for it and the contract's circuits", async () => {
    const { prefetch, DUST_SPEND_K } = await import('../src/prover.js');
    const asked: string[] = [];
    const km = {
      lookupKey: async (loc: string) => {
        asked.push(loc);
        return undefined;
      },
      getParams: async (k: number) => {
        asked.push(`k${k}`);
        return new Uint8Array();
      },
    };
    const ir = readFileSync(join(import.meta.dirname, '..', '..', 'contract', 'managed', 'notary', 'zkir', 'notarize.bzkir'));
    expect(await prefetch(km, [ir])).toEqual([8, DUST_SPEND_K]);
    expect(asked.sort()).toEqual([`k${DUST_SPEND_K}`, 'k8', 'midnight/dust/spend'].sort());
  });

  // The pinned DUST spend size, checked against the real circuit when a
  // cache already holds it (no network in unit tests).
  const cached = join(paramsCacheDir(), 'dust', String(V9_GENERATION), 'spend.bzkir');
  it.skipIf(!existsSync(cached) || sha(readFileSync(cached)) !== V9_FILES['dust/spend.bzkir'])(
    'DUST_SPEND_K matches the cached dust/10/spend circuit',
    async () => {
      const { DUST_SPEND_K } = await import('../src/prover.js');
      expect(await circuitK(readFileSync(cached))).toBe(DUST_SPEND_K);
    },
    30_000,
  );
});
