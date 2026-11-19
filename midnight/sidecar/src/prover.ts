// Proving in this process (docs/NOTARIZE.md, option C): the wallet SDK's
// WASM prover for both the contract call and the wallet's own proofs (the
// DUST fee spend), with Midnight's key material and public parameters cached
// on disk, where the ledger's own tools keep them.
//
// The proof server, by contrast, fetches the same files into its own cache.
// Here nothing but Node and the network to the node and indexer is needed,
// plus one download of the parameters (verified, then cached).

import { createHash } from 'node:crypto';
import { mkdir, readFile, rename, rm, writeFile } from 'node:fs/promises';
import { homedir } from 'node:os';
import { dirname, join } from 'node:path';
import { Effect } from 'effect';
import { WasmProver } from '@midnightntwrk/wallet-sdk-prover-client/effect';
import {
  PROVIDER_ERROR_CODES,
  ZKConfigRegistry,
  createLedger9ProofProvider,
  zkConfigToProvingKeyMaterial,
  type ProofProvider,
  type ZKConfigProvider,
} from '@midnight-ntwrk/midnight-js-types';
import { ZkArtifactIntegrityError, hasErrorCode } from '@midnight-ntwrk/midnight-js-utils';

/** What the zkir runtimes read key material through (zkir-v2/v3 `KeyMaterialProvider`). */
export type ProvingKeyMaterial = { proverKey: Uint8Array; verifierKey: Uint8Array; ir: Uint8Array };
export type KeyMaterialProvider = {
  lookupKey(keyLocation: string): Promise<ProvingKeyMaterial | undefined>;
  getParams(k: number): Promise<Uint8Array>;
};

/** Where the ledger's data provider reads parameters from: `MIDNIGHT_PARAM_SOURCE`, else this. */
export const DEFAULT_PARAM_SOURCE = 'https://srs.midnight.network/';

/**
 * The cache directory, as midnight-ledger's `base-crypto` data provider picks
 * it: `$MIDNIGHT_PP`, else `$XDG_CACHE_HOME/midnight/zk-params`, else
 * `~/.cache/midnight/zk-params`. The layout is the host's (`bls_midnight_2p14`,
 * `dust/10/spend.prover`, …), so the cache is shared with a native proof server
 * and the ledger's other tools.
 */
export function paramsCacheDir(env: NodeJS.ProcessEnv = process.env, home: () => string = homedir): string {
  if (env.MIDNIGHT_PP) return env.MIDNIGHT_PP;
  if (env.XDG_CACHE_HOME) return join(env.XDG_CACHE_HOME, 'midnight', 'zk-params');
  return join(home(), '.cache', 'midnight', 'zk-params');
}

export function paramSource(env: NodeJS.ProcessEnv = process.env): string {
  return env.MIDNIGHT_PARAM_SOURCE || DEFAULT_PARAM_SOURCE;
}

/**
 * Ledger-v9's key material: circuit generation 10, as `midnight-ledger`
 * `ledger-9.1.0.2` declares it. A copy of the wallet SDK's own pins
 * (`@midnightntwrk/wallet-sdk-prover-client` 2.0.1, `effect/KeyMaterial.js`
 * `V9KeyMaterial`, which the package doesn't export); a test checks the two
 * agree, so a wallet SDK upgrade can't leave them behind unnoticed.
 */
export const V9_GENERATION = 10;
export const V9_FILES: Readonly<Record<string, string>> = {
  'zswap/spend.prover': '19d234b5c68b7212ad6b0ec9334a95594748154128f3704eb576bcc843cc5c45',
  'zswap/spend.verifier': '544554effd7ae9fb9063be52a9ec2a986756301071fcd97bb4598fb45a335658',
  'zswap/spend.bzkir': '7cb5bbcf67cb212a3336fb439a77e8f32f0aa8a56185c8e1247d6cbfc7300205',
  'zswap/output.prover': 'd992b04f13c3fd432f55fb8bfe6466d87bc181f1a2acf233ec228030bbdd4ed8',
  'zswap/output.verifier': '72e8074856f2f5c504ade25a86a2b8902c64aeb9497c4c8e6b26dea842a0ab08',
  'zswap/output.bzkir': '91dc8b401dd8385e8d29eaac018c70b578505f48c7952452ef319bc397fa1f1b',
  'zswap/sign.prover': 'fe7268dd2bdd107f862f881ac3c5bc71a6df77ce80bfed51cf71514648e660e0',
  'zswap/sign.verifier': 'e39a727caa0de167e6dd6122a9e3b758fecf48f9093ab77c0309648de8ce07e1',
  'zswap/sign.bzkir': '37ea2094516e145a738126307cf92bd293f7cb524b1ccd49fa6f3225a9ec3a50',
  'dust/spend.prover': '3dff9f54add761350ad02621a425d67fe3d656c8145fef8ef147870489ffdc81',
  'dust/spend.verifier': 'd15a1295780549f534287a39c938005e1faa3232be21861573bd0cdb148949cb',
  'dust/spend.bzkir': 'd211cacb22391b9db60f945787d98c16d344cbb4790246132117084c080399c1',
};
/** The public parameters `bls_midnight_2p<k>`, as `base-crypto` declares them. */
export const PARAMS: Readonly<Record<number, string>> = {
  0: '59b30b3114a34ccbbfb599376e178fb8d9b3366cae2174c2f1da20e75847f823',
  1: 'bbe04fe3c70d0c138447cb086b4baddc30cb8bb2a004114bc02e6f739516280e',
  2: '80e15568fa1a0117db893239be7fa5e34a6bcc3a8c3bfa7709534b9cb88eb6c1',
  3: '4be827a6472193df80d8f08b4b25a85baef436fdd1965d89b6af89f4ec4e99e2',
  4: '232f401fad10c7ddf8828d2aa4c85c6506c5da09795998cecaeb9f75fc8f6ada',
  5: '0a1c9229f315fc1868ff25f668fb83aec4d09f4f23a706b5197c692c619d72c6',
  6: 'cf2ad6be7d0fedf5bec2aaa35f6be4aca33053d74268fdf5aa54fcb2891ea6df',
  7: 'e82ae890c080188355f37feaffe91372584cd810615082d9143d4dec0453fd9d',
  8: '909b707551eaaea79828e883cde6fc46ab15986c3b1d791bed462c9e2805c933',
  9: 'b9009f1098bcefffec3c461ab3a5e3a17f7e5599f0f08c70fcdc55a89227bcbd',
  10: '46b2290933cbed4c378889e4ba971f1a92888331ffb09466acd4ff61a1e2cb42',
  11: '9901589d7956ff58be0d85569b2f455b77b58c3758026ffb5bbe4807000b96d1',
  12: 'ef08eb3fcf62df8f72c515cffa027e681808b530cb016eea104115545ef6d5c8',
  13: 'd3324910969c4cc54143b8045b649e5c3a4bd5fb7b8f85fe1b770f640ce1c803',
  14: 'fc253016885ec830e97808c9ec920bb5cab5c21af590380a6cb5eb0538e2b244',
  15: '724c7c3d779148bb113c7ee9c034b2f27db16e6bdf315fde90105a9bad00b1de',
  16: '09c877216d6589b370263e18af40a030a901b41a7a7c37ef58c9901db41f05c6',
  17: '4a9ef6c7c0619aab74eede44b13e753e3ba54508a02dd3b7106a949aabb73b74',
  18: 'e8436dc5d8b598f169c127c745135d889744007e6d384ff126df8d1332522f86',
  19: '8e8dc15c4362f05c912f1e770559a3945db3e58a374def416ed5d3e65ad5b10e',
  20: '1cc62978558fdc1e445cd70cfd9a86ec3c2e2151b6d74811232d37faf9133ff1',
  21: '9cf1644a87f0f027ae5fc6278f91d823a6334ff3e338a29e2f2ef57d071ed64d',
  22: 'e8ad5eed936d657a0fb59d2a55ba19f81a3083bb3554ef88f464f5377e9b2c2f',
  23: '09399d05f9f50875dfdd87dc9903d40c897eaafa9ec8cbb08bace853ecc36c0c',
  24: 'b0e6fa7a4ab4a79a1e6560966f267556409db44bab6d5fab3711ad6c6b623207',
  25: '3289a751c938988cd2f54154d8722d1eda2cd11593064afdde82099b24ff4a58',
};

/** Builtin key locations the ledger asks for, by the file stem the host uses. */
const BUILTINS: Readonly<Record<string, string>> = {
  'midnight/zswap/spend': 'zswap/spend',
  'midnight/zswap/output': 'zswap/output',
  'midnight/zswap/sign': 'zswap/sign',
  'midnight/dust/spend': 'dust/spend',
};

/**
 * The parameters or key material could not be had: not cached, and the
 * download failed or didn't match its declared hash. The sidecar answers
 * `PARAMS_UNAVAILABLE`.
 */
export class ProvingParamsError extends Error {
  override readonly name = 'ProvingParamsError';
  constructor(
    message: string,
    readonly file: string,
    options?: { cause?: unknown },
  ) {
    super(message, options);
  }
}

export type CacheStats = {
  /** Files read from the cache. */
  hits: number;
  /** Files downloaded (and written to the cache). */
  downloads: number;
  downloadedBytes: number;
  downloadMs: number;
};

export type CacheOptions = {
  dir: string;
  source?: string;
  log?: (msg: string) => void;
  /** Injected for tests. */
  fetch?: typeof globalThis.fetch;
  /** Per-file download timeout. */
  timeoutMs?: number;
  /** Attempts per file when the failure may pass (no answer, 5xx, 429). */
  attempts?: number;
  /** Wait before attempt n+1: n times this. */
  retryDelayMs?: number;
  /** The hashes to check against; ledger-v9's by default. Replaced in tests. */
  pins?: { files: Readonly<Record<string, string>>; params: Readonly<Record<number, string>> };
};

const sha256 = (bytes: Uint8Array) => createHash('sha256').update(bytes).digest('hex');
const mb = (n: number) => `${(n / 1e6).toFixed(1)} MB`;

/**
 * Midnight's key material and parameters, through a disk cache. Every file is
 * checked against its declared SHA-256, when read from the cache as well as
 * after a download (a bad cached file is fetched again). Downloads are written
 * to a temporary file and renamed, so a crash leaves no partial file. Each file
 * is read once per process.
 */
export function cachedKeyMaterial(opts: CacheOptions): KeyMaterialProvider & { stats(): CacheStats } {
  const source = new URL(opts.source ?? DEFAULT_PARAM_SOURCE);
  if (!source.pathname.endsWith('/')) source.pathname += '/';
  const fetchFn = opts.fetch ?? globalThis.fetch;
  const log = opts.log ?? (() => {});
  const timeoutMs = opts.timeoutMs ?? 120_000;
  const attempts = Math.max(1, opts.attempts ?? 3);
  const retryDelayMs = opts.retryDelayMs ?? 1000;
  const stats: CacheStats = { hits: 0, downloads: 0, downloadedBytes: 0, downloadMs: 0 };
  const memo = new Map<string, Promise<Uint8Array>>();
  const pins = opts.pins ?? { files: V9_FILES, params: PARAMS };

  const download = async (name: string, expected: string): Promise<Uint8Array> => {
    const url = new URL(name, source);
    let lastError: unknown;
    for (let attempt = 1; attempt <= attempts; attempt++) {
      const started = Date.now();
      let res: Response;
      try {
        res = await fetchFn(url, { signal: AbortSignal.timeout(timeoutMs) });
      } catch (cause) {
        lastError = new ProvingParamsError(`couldn't download ${url.href}: ${errorMessage(cause)}`, name, { cause });
        if (attempt < attempts) await sleep(retryDelayMs * attempt);
        continue;
      }
      if (!res.ok) {
        lastError = new ProvingParamsError(`${url.href} answered HTTP ${res.status}`, name);
        if ((res.status >= 500 || res.status === 429) && attempt < attempts) {
          await sleep(retryDelayMs * attempt);
          continue;
        }
        break;
      }
      let bytes: Uint8Array;
      try {
        bytes = new Uint8Array(await res.arrayBuffer());
      } catch (cause) {
        lastError = new ProvingParamsError(`the download of ${url.href} broke off: ${errorMessage(cause)}`, name, { cause });
        if (attempt < attempts) await sleep(retryDelayMs * attempt);
        continue;
      }
      const actual = sha256(bytes);
      if (actual !== expected) {
        throw new ProvingParamsError(`${url.href} hashes to ${actual}, but the ledger declares ${expected}`, name);
      }
      stats.downloads++;
      stats.downloadedBytes += bytes.length;
      stats.downloadMs += Date.now() - started;
      log(`downloaded ${name} (${mb(bytes.length)}) in ${((Date.now() - started) / 1000).toFixed(1)} s`);
      return bytes;
    }
    throw lastError instanceof Error ? lastError : new ProvingParamsError(`couldn't download ${url.href}`, name);
  };

  const store = async (path: string, bytes: Uint8Array) => {
    const tmp = `${path}.${process.pid}.${Date.now()}.part`;
    try {
      await mkdir(dirname(path), { recursive: true });
      await writeFile(tmp, bytes);
      await rename(tmp, path);
    } catch (err) {
      // A read-only or full cache only costs a download next time.
      await rm(tmp, { force: true }).catch(() => {});
      log(`couldn't cache ${path}: ${errorMessage(err)}`);
    }
  };

  const read = async (name: string, expected: string): Promise<Uint8Array> => {
    const path = join(opts.dir, name);
    const cached = await readFile(path).catch(() => null);
    if (cached !== null) {
      if (sha256(cached) === expected) {
        stats.hits++;
        return new Uint8Array(cached.buffer, cached.byteOffset, cached.byteLength);
      }
      log(`cached ${path} doesn't match its hash; downloading it again`);
    } else {
      log(`${name} is not cached in ${opts.dir}; downloading it from ${source.href}`);
    }
    const bytes = await download(name, expected);
    await store(path, bytes);
    return bytes;
  };

  const file = (name: string, expected: string): Promise<Uint8Array> => {
    let p = memo.get(name);
    if (!p) {
      p = read(name, expected);
      memo.set(name, p);
      // A failure isn't kept: the next request tries again.
      p.catch(() => memo.delete(name));
    }
    return p;
  };

  return {
    async lookupKey(keyLocation) {
      const stem = BUILTINS[keyLocation];
      if (stem === undefined) return undefined;
      const path = stem.replace('/', `/${V9_GENERATION}/`);
      const want = (kind: string) => {
        const expected = pins.files[`${stem}.${kind}`];
        if (!expected) throw new ProvingParamsError(`no declared hash for ${stem}.${kind}`, `${path}.${kind}`);
        return file(`${path}.${kind}`, expected);
      };
      const [proverKey, verifierKey, ir] = await Promise.all([want('prover'), want('verifier'), want('bzkir')]);
      return { proverKey, verifierKey, ir };
    },
    getParams(k) {
      const expected = pins.params[k];
      if (expected === undefined) return Promise.reject(new ProvingParamsError(`no public parameters for k = ${k}`, `bls_midnight_2p${k}`));
      return file(`bls_midnight_2p${k}`, expected);
    },
    stats: () => ({ ...stats }),
  };
}

/**
 * Midnight's builtins from `base`, and the contract's own circuits from the
 * compiled artifacts, resolved the way midnight-js's HTTP proof provider does
 * (`ZKConfigRegistry`, then the bare circuit name).
 */
export function withContractKeys(base: KeyMaterialProvider, zkConfigProvider: ZKConfigProvider<string>): KeyMaterialProvider {
  const registry = new ZKConfigRegistry([zkConfigProvider]);
  return {
    async lookupKey(keyLocation) {
      if (BUILTINS[keyLocation] !== undefined) return base.lookupKey(keyLocation);
      const resolved = await registry.resolveKeyLocation(keyLocation);
      if (resolved !== undefined) return zkConfigToProvingKeyMaterial(resolved);
      try {
        return zkConfigToProvingKeyMaterial(await zkConfigProvider.get(keyLocation));
      } catch (error) {
        if (error instanceof ZkArtifactIntegrityError || hasErrorCode(error, PROVIDER_ERROR_CODES.ZK_ARTIFACT_FETCH_FAILED)) throw error;
        return undefined;
      }
    },
    getParams: (k) => base.getParams(k),
  };
}

/**
 * midnight-js's ProofProvider, proving in this process with the wallet SDK's
 * WASM prover (a worker thread per proof; ZKIR v2 and v3 both).
 */
export function inProcessProofProvider(keyMaterial: KeyMaterialProvider): ProofProvider {
  const prover = Effect.runSync(WasmProver.create({ keyMaterialProvider: keyMaterial }));
  return createLedger9ProofProvider(prover.asProvingProvider() as never);
}

/**
 * The size `k` of ledger-v9's DUST spend circuit (`dust/10/spend`), read with
 * `circuitK` on 2026-11-19. Pinned because reading it takes about 5 s of
 * blocking WASM work. If it were wrong, the prefetch would only miss a file
 * that the first proof then downloads.
 */
export const DUST_SPEND_K = 13;

/**
 * Fetch what a notarization will need ahead of time: the DUST spend circuit
 * (every fee needs it), its public parameters, and those of the given
 * contract circuits (their sizes read from the circuits).
 */
export async function prefetch(km: KeyMaterialProvider, contractIrs: Uint8Array[] = []): Promise<number[]> {
  const ks = new Set<number>([DUST_SPEND_K]);
  for (const ir of contractIrs) ks.add(await circuitK(ir));
  await Promise.all([km.lookupKey('midnight/dust/spend'), ...[...ks].map((k) => km.getParams(k))]);
  return [...ks].sort((a, b) => a - b);
}

/** The size `k` of a serialized circuit, ZKIR v2 or v3. */
export async function circuitK(ir: Uint8Array): Promise<number> {
  const v3 = Buffer.from(ir.subarray(0, 32)).toString('latin1').startsWith('midnight:ir-source[v3');
  const zkir = v3 ? await import('@midnightntwrk/zkir-v3') : await import('@midnightntwrk/zkir-v2');
  return zkir.Zkir.deserialize(ir).getK();
}

function errorMessage(err: unknown): string {
  if (err instanceof Error) {
    const cause = (err as { cause?: unknown }).cause;
    return cause instanceof Error && cause.message !== err.message ? `${err.message} (${cause.message})` : err.message;
  }
  return String(err);
}

const sleep = (ms: number) => new Promise((r) => setTimeout(r, ms));
