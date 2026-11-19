// Bundle the sidecar into bundle/: main.js plus the few files that can't be
// inlined. No node_modules is needed at run time:
//
//   bundle/main.js            src/main.ts and every JS dependency, ESM
//   bundle/*-<hash>.js        chunks for the SDK's dynamic import()s
//   bundle/wasm/<pkg>/*.wasm  the WebAssembly the Midnight packages load
//   bundle/native/classic-level/prebuilds/  classic-level's N-API addons
//   bundle/notary/            the notary contract's keys, zkir and compiler info
//
// The notary contract's generated JavaScript is bundled in (it can't be loaded
// at run time: its `import '@midnight-ntwrk/compact-runtime'` would not
// resolve, and it must share the bundle's compact-runtime). The tsc build
// (`npm run build`, dist/main.js) is unchanged.
//
//   node scripts/bundle.mjs [--all-platforms]
//
// By default only the classic-level addon for this OS/arch is copied;
// `--all-platforms` copies every prebuild it ships.

import { build } from 'esbuild';
import { cpSync, existsSync, mkdirSync, readdirSync, readFileSync, rmSync, statSync } from 'node:fs';
import { spawnSync } from 'node:child_process';
import { dirname, join, relative, sep } from 'node:path';
import { fileURLToPath } from 'node:url';

const root = join(dirname(fileURLToPath(import.meta.url)), '..');
const out = join(root, 'bundle');
const contractDir = join(root, '..', 'contract', 'managed', 'notary');
const contractIndex = join(contractDir, 'contract', 'index.js');
const allPlatforms = process.argv.includes('--all-platforms');

const started = Date.now();
rmSync(out, { recursive: true, force: true });
mkdirSync(out, { recursive: true });

// wasm-bindgen's Node loaders (`*_wasm*_fs.js`) read their .wasm with
// readFileSync(join(dirname(import.meta.url), '<name>.wasm')). Bundled,
// import.meta.url is bundle/main.js, and two packages use the same file name
// (zkir-v2/v3, onchain-runtime-v3/v4), so each is sent to wasm/<scope>/<pkg>/.
const wasmFiles = [];
const wasmPaths = {
  name: 'wasm-paths',
  setup(b) {
    b.onLoad({ filter: /_wasm(_v\d+)?_fs\.js$/ }, (args) => {
      const pkgDir = dirname(args.path);
      const pkg = relative(join(root, 'node_modules'), pkgDir).split(sep).join('/');
      if (pkg.startsWith('..')) throw new Error(`wasm loader outside node_modules: ${args.path}`);
      let src = readFileSync(args.path, 'utf8');
      const literals = [...src.matchAll(/'([\w.-]+\.wasm)'/g)];
      if (literals.length !== 1) throw new Error(`expected one .wasm path in ${args.path}, found ${literals.length}`);
      const file = literals[0][1];
      src = src.replace(`'${file}'`, `'wasm/${pkg}/${file}'`);
      wasmFiles.push({ from: join(pkgDir, file), to: join(out, 'wasm', pkg, file) });
      return { contents: src, loader: 'js', resolveDir: pkgDir };
    });
  },
};

// classic-level loads its addon with node-gyp-build(__dirname). Bundled,
// __dirname is bundle/, so point it at bundle/native/classic-level instead.
const nativeLevel = {
  name: 'classic-level-addon',
  setup(b) {
    b.onLoad({ filter: /[\\/]classic-level[\\/]binding\.js$/ }, (args) => {
      const src = readFileSync(args.path, 'utf8');
      const want = "require('node-gyp-build')(__dirname)";
      if (!src.includes(want)) throw new Error(`unexpected ${args.path}; update scripts/bundle.mjs`);
      return {
        contents: src.replace(want, "require('node-gyp-build')(require('node:path').join(__dirname, 'native', 'classic-level'))"),
        loader: 'js',
        resolveDir: dirname(args.path),
      };
    });
  },
};

// src/notary.ts loads the contract with `await import(url)` at run time.
// Make that a static path so esbuild bundles the contract, and resolve the
// contract's own imports from this package so it gets the same compact-runtime.
const notaryContract = {
  name: 'notary-contract',
  setup(b) {
    b.onLoad({ filter: /[\\/]src[\\/]notary\.ts$/ }, (args) => {
      const src = readFileSync(args.path, 'utf8');
      const want = 'await import(url)';
      const count = src.split(want).length - 1;
      if (count !== 1) throw new Error(`expected one \`${want}\` in src/notary.ts, found ${count}; update scripts/bundle.mjs`);
      return { contents: src.replace(want, `await import(${JSON.stringify(contractIndex)})`), loader: 'ts', resolveDir: dirname(args.path) };
    });
    b.onResolve({ filter: /^[^./]/ }, async (args) => {
      if (!args.importer.startsWith(dirname(contractIndex)) || args.pluginData === 'notary-contract') return undefined;
      return b.resolve(args.path, { kind: args.kind, resolveDir: root, pluginData: 'notary-contract' });
    });
  },
};

const result = await build({
  entryPoints: { main: join(root, 'src', 'main.ts') },
  outdir: out,
  // Code splitting keeps the SDK's dynamic import()s (e.g. midnight-js's
  // ledger-8 engine) as real ESM chunks. Without it esbuild wraps everything
  // they reach in lazy initializers, and some of those are never run because
  // the packages declare "sideEffects": false (ContractExecutableRuntime.make
  // is then undefined at deploy time).
  splitting: true,
  chunkNames: '[name]-[hash]',
  bundle: true,
  platform: 'node',
  format: 'esm',
  target: 'node22',
  sourcemap: false,
  legalComments: 'eof',
  metafile: true,
  logLevel: 'warning',
  // Optional native speed-up for msgpackr; it falls back to plain JS without it.
  external: ['msgpackr-extract'],
  // CommonJS dependencies call require() and read __dirname/__filename.
  // `define` only replaces free uses, so modules that declare their own
  // __dirname (the wasm loaders do) keep theirs.
  define: { __dirname: '__metisDir', __filename: '__metisFilename' },
  banner: {
    js: [
      "import { createRequire as __metisCreateRequire } from 'node:module';",
      "import { fileURLToPath as __metisFileURLToPath } from 'node:url';",
      "import { dirname as __metisDirname } from 'node:path';",
      'const require = __metisCreateRequire(import.meta.url);',
      'const __metisFilename = __metisFileURLToPath(import.meta.url);',
      'const __metisDir = __metisDirname(__metisFilename);',
    ].join('\n'),
  },
  plugins: [wasmPaths, nativeLevel, notaryContract],
});

// The side files.
for (const { from, to } of wasmFiles) {
  mkdirSync(dirname(to), { recursive: true });
  cpSync(from, to);
}
const prebuilds = join(root, 'node_modules', 'classic-level', 'prebuilds');
const nativeOut = join(out, 'native', 'classic-level', 'prebuilds');
const platformDir = `${process.platform}-${process.arch}`;
for (const dir of readdirSync(prebuilds)) {
  // darwin ships one universal "darwin-x64+arm64" directory.
  const matches = dir === platformDir || (dir.startsWith(`${process.platform}-`) && dir.split('-')[1].split('+').includes(process.arch));
  if (allPlatforms || matches) cpSync(join(prebuilds, dir), join(nativeOut, dir), { recursive: true });
}
if (!existsSync(nativeOut)) throw new Error(`classic-level has no prebuild for ${platformDir}`);
const notaryOut = join(out, 'notary');
for (const part of readdirSync(contractDir)) {
  if (part !== 'contract') cpSync(join(contractDir, part), join(notaryOut, part), { recursive: true });
}

// Every output file must at least parse (the banner's names could clash).
const jsFiles = readdirSync(out).filter((f) => f.endsWith('.js'));
for (const f of jsFiles) {
  const r = spawnSync(process.execPath, ['--check', join(out, f)], { stdio: ['ignore', 'ignore', 'inherit'] });
  if (r.status !== 0) throw new Error(`bundle/${f} does not parse`);
}

// Report.
const size = (p) => (statSync(p).isDirectory() ? readdirSync(p).reduce((n, e) => n + size(join(p, e)), 0) : statSync(p).size);
const mb = (n) => `${(n / 1024 / 1024).toFixed(1)} MB`;
const inputs = Object.keys(result.metafile.inputs);
const wasmPkgs = wasmFiles.map((w) => relative(join(out, 'wasm'), dirname(w.to))).join(', ');
console.log(`bundle/ in ${Date.now() - started} ms: ${inputs.length} modules`);
console.log(`  *.js     ${mb(jsFiles.reduce((n, f) => n + size(join(out, f)), 0))} (main.js and ${jsFiles.length - 1} chunks)`);
console.log(`  wasm/    ${mb(size(join(out, 'wasm')))} (${wasmPkgs})`);
console.log(`  native/  ${mb(size(join(out, 'native')))} (classic-level: ${readdirSync(nativeOut).join(', ')})`);
console.log(`  notary/  ${mb(size(notaryOut))}`);
console.log(`  total    ${mb(size(out))}`);
