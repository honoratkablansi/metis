// Build the notarize page into dist/:
//   notarize.html   the page (Metis puts the session token in it)
//   notarize.js     every script, one ES module (esbuild)
//   *.wasm          the ledger and on-chain runtime WebAssembly the module loads
//
// The Midnight WASM packages are wasm-bindgen "bundler" builds: they
// `import * as wasm from "./x_bg.wasm"` (the ES module integration proposal).
// esbuild has no loader for that, so the plugin below replaces each .wasm
// import with a small module that fetches the file next to notarize.js
// (keeping the ?token= query), instantiates it with its imports, and
// re-exports its exports. It uses top-level await, hence `format: 'esm'`.
// Streaming compilation is used because Chrome refuses synchronous
// compilation of modules over 8 MB on the main thread (the ledger's is 10.8 MB).
//
// Ledger 8 is never loaded: the notary contract is compiled for ledger 9, so
// midnight-js's dynamic imports of the ledger-8 runtime are replaced with a
// stub that throws if ever reached.

import { build } from 'esbuild';
import { createHash } from 'node:crypto';
import { copyFileSync, mkdirSync, readFileSync, rmSync, statSync, writeFileSync } from 'node:fs';
import { basename, dirname, join } from 'node:path';
import { fileURLToPath } from 'node:url';

const root = join(dirname(fileURLToPath(import.meta.url)), '..');
const dist = join(root, 'dist');
const check = process.argv.includes('--metafile');

rmSync(dist, { recursive: true, force: true });
mkdirSync(dist, { recursive: true });

/** @type {Map<string, string>} wasm source path -> emitted file name */
const emitted = new Map();

/** @type {import('esbuild').Plugin} */
const wasmPlugin = {
  name: 'wasm-esm-integration',
  setup(b) {
    b.onResolve({ filter: /\.wasm$/ }, (args) => ({
      path: join(args.resolveDir, args.path),
      namespace: 'wasm-module',
    }));
    b.onLoad({ filter: /.*/, namespace: 'wasm-module' }, (args) => {
      const bytes = readFileSync(args.path);
      const module = new WebAssembly.Module(bytes);
      const hash = createHash('sha256').update(bytes).digest('hex').slice(0, 12);
      const name = `${basename(args.path, '.wasm')}.${hash}.wasm`;
      if (!emitted.has(args.path)) {
        copyFileSync(args.path, join(dist, name));
        emitted.set(args.path, name);
      }
      const importModules = [...new Set(WebAssembly.Module.imports(module).map((i) => i.module))];
      const exportsList = WebAssembly.Module.exports(module).map((e) => e.name);
      const lines = [];
      importModules.forEach((m, i) => lines.push(`import * as __i${i} from ${JSON.stringify(m)};`));
      lines.push(
        `const __url = new URL(${JSON.stringify(name)}, import.meta.url);`,
        `__url.search = new URL(import.meta.url).search;`,
        `const __imports = {${importModules.map((m, i) => `${JSON.stringify(m)}: __i${i}`).join(', ')}};`,
        `const __res = await fetch(__url);`,
        `if (!__res.ok) throw new Error('loading ' + ${JSON.stringify(name)} + ': HTTP ' + __res.status);`,
        `const { instance: __instance } = await WebAssembly.instantiateStreaming(__res, __imports);`,
        `const __e = __instance.exports;`,
      );
      exportsList.forEach((n, i) => lines.push(`const __x${i} = __e[${JSON.stringify(n)}];`));
      lines.push(`export { ${exportsList.map((n, i) => `__x${i} as ${JSON.stringify(n)}`).join(', ')} };`);
      return { contents: lines.join('\n'), loader: 'js', resolveDir: dirname(args.path) };
    });
  },
};

/**
 * Dynamic `import()`s in this graph only load the ledger-8 runtime
 * (midnight-js-protocol's `./v8.js` and `./engine.js`). Bundled, they would
 * make esbuild wrap the shared modules in lazy async initialisers, which
 * deadlock on the WebAssembly modules' top-level await. They are replaced
 * with a module that throws: this page only builds ledger-9 transactions.
 * The build lists what it replaced, so a new dynamic import gets noticed.
 * @type {import('esbuild').Plugin}
 */
const noLedger8 = {
  name: 'no-ledger-8',
  setup(b) {
    b.onResolve({ filter: /.*/ }, (args) => {
      if (args.kind !== 'dynamic-import' && !/^@midnightntwrk\/ledger-v8$|^@midnight-ntwrk\/onchain-runtime-v3$/.test(args.path)) return undefined;
      const from = args.importer.replace(`${root}/node_modules/`, '');
      stubbed.add(`${args.path} (from ${from})`);
      return { path: args.path, namespace: 'no-ledger-8' };
    });
    b.onLoad({ filter: /.*/, namespace: 'no-ledger-8' }, (args) => ({
      contents: `throw new Error(${JSON.stringify(`${args.path} is not bundled: this page only builds ledger-9 transactions`)});`,
      loader: 'js',
    }));
  },
};
/** @type {Set<string>} */
const stubbed = new Set();

/**
 * Node's `assert`, which @subsquid/scale-codec (under the wallet SDK's address
 * format, used by midnight-js-utils) requires. It only calls `assert(v, msg)`
 * and `assert.strictEqual(a, b, msg)`.
 */
/** @type {import('esbuild').Plugin} */
const assertShim = {
  name: 'assert-shim',
  setup(b) {
    b.onResolve({ filter: /^assert$/ }, () => ({ path: 'assert', namespace: 'assert-shim' }));
    b.onLoad({ filter: /.*/, namespace: 'assert-shim' }, () => ({
      contents: `function assert(v, m) { if (!v) throw new Error(m || 'assertion failed'); }
assert.ok = assert;
assert.strictEqual = (a, b, m) => { if (a !== b) throw new Error(m || 'expected ' + String(a) + ' to equal ' + String(b)); };
module.exports = assert;`,
      loader: 'js',
    }));
  },
};

// The page only accepts ZK keys that match the compiled contract it bundles:
// FetchZkConfigProvider checks the manifest against this hash, and every key
// against the manifest.
const manifestSha256 = createHash('sha256')
  .update(readFileSync(join(root, '..', 'contract', 'managed', 'notary', 'compiler', 'contract-manifest.json')))
  .digest('hex');

const result = await build({
  entryPoints: [join(root, 'src', 'page.ts')],
  outfile: join(dist, 'notarize.js'),
  bundle: true,
  format: 'esm',
  platform: 'browser',
  target: ['chrome120', 'firefox121', 'safari17'],
  minify: true,
  sourcemap: false,
  legalComments: 'eof',
  // The compiled contract (midnight/contract/managed) has no node_modules of its own.
  nodePaths: [join(root, 'node_modules')],
  define: {
    'process.env.NODE_ENV': '"production"',
    global: 'globalThis',
    __NOTARY_MANIFEST_SHA256__: JSON.stringify(manifestSha256),
  },
  plugins: [wasmPlugin, noLedger8, assertShim],
  metafile: true,
  logLevel: 'warning',
});

const html = readFileSync(join(root, 'static', 'notarize.html'), 'utf8');
writeFileSync(join(dist, 'notarize.html'), html);
const files = ['notarize.html', 'notarize.js', ...emitted.values()];
writeFileSync(join(dist, 'files.json'), `${JSON.stringify(files, null, 2)}\n`);
if (check) writeFileSync(join(dist, 'meta.json'), JSON.stringify(result.metafile));

for (const s of stubbed) console.log(`stubbed out: ${s}`);
const kb = (f) => (statSync(join(dist, f)).size / 1024).toFixed(0).padStart(7);
for (const f of files) console.log(`${kb(f)} KB  dist/${f}`);
