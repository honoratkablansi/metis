#!/usr/bin/env node
// End-to-end test of the app's Notarize path on the native backend
// (docs/NOTARIZE.md §9 B1) against the local devnet.
//
//   WALLETS=/path/to/wallets.json WALLET=B node midnight/devnet/e2e-app-native.mjs
//
// `metis notarize --task <id>` (without --dev-sidecar or --native) runs the
// same code as the app's Notarize dialog: settings.json, the seed store, the
// backend boundary (src/notarize.rs) with its default backend, the native one
// (src/notarize_native.rs over src/native), and the notarization records.
// This script drives it in a throwaway METIS_CONFIG_DIR / METIS_DATA_DIR:
//
// 1. Use CONTRACT, or deploy a notary contract with the sidecar (the only
//    step that needs Node and a proof server).
// 2. Notarize a task with the proof server URL set to a closed port and the
//    Node binary set to a path that doesn't exist: neither may be used.
//    Check the confirmed row, that the `submitted` hash is the one that
//    landed, and the proof with `metis verify-proof`.
// 3. Crash and resume: notarize another task, kill Metis right after the
//    transaction was handed over, then `metis notarize --resume` until the
//    row is confirmed through the indexer (same transaction, no second one).
// 4. Refusals: Notarize off, no contract, a contract that doesn't exist, no
//    keyring (an unreachable D-Bus session), the dev seed file on Preview,
//    and ZK parameters that can't be downloaded (empty cache, unreachable
//    source). The seed never appears in any output.
//
// The wallet seed comes from the wallets file and reaches Metis through
// METIS_DEV_SEED_FILE (a 0600 file), honoured on `undeployed` only. Every
// Metis run gets an unreachable D-Bus address, so the user's real keyring
// is never touched.
//
// Environment (all optional): WALLETS, WALLET (default B), METIS_BIN (a
// default-features build; default: `cargo build`), CONTRACT (skip the
// deploy), NODE_URL, INDEXER_URL, PROOF_SERVER_URL (deploy only), KEEP_TMP=1.

import { spawn, spawnSync } from 'node:child_process';
import { chmodSync, copyFileSync, existsSync, mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { dirname, join, resolve } from 'node:path';
import { createInterface } from 'node:readline';
import { fileURLToPath } from 'node:url';

const here = dirname(fileURLToPath(import.meta.url));
const repo = resolve(here, '..', '..');
const sidecarDir = join(repo, 'midnight', 'sidecar');
const env = {
  wallets: process.env.WALLETS ?? join(here, 'wallets.json'),
  wallet: process.env.WALLET ?? 'B',
  node: process.env.NODE_URL ?? 'ws://127.0.0.1:19944',
  indexer: process.env.INDEXER_URL ?? 'http://127.0.0.1:18088/api/v4/graphql',
  proofServer: process.env.PROOF_SERVER_URL ?? 'http://127.0.0.1:16300',
};
// Nothing listens on port 9 (discard): any use of these fails at once.
const CLOSED_PROOF_SERVER = 'http://127.0.0.1:9';
const MISSING_NODE = '/nonexistent/metis-e2e/node';

const t0 = Date.now();
const stamp = () => `${((Date.now() - t0) / 1000).toFixed(1).padStart(6)} s`;
const say = (msg) => console.log(`[${stamp()}] ${msg}`);
let failures = 0;
const check = (ok, what, detail = '') => {
  console.log(`${ok ? 'PASS' : 'FAIL'}  ${what}${detail ? `: ${detail}` : ''}`);
  if (!ok) failures++;
  return ok;
};
const die = (msg) => {
  console.error(`e2e-app-native: ${msg}`);
  process.exit(2);
};
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
/** Every Metis output, to check the seed never shows. */
const outputs = [];

// ----- setup -----------------------------------------------------------------

async function health() {
  const idx = await fetch(env.indexer, {
    method: 'POST',
    headers: { 'content-type': 'application/json' },
    body: JSON.stringify({ query: '{ block { height } }' }),
  }).then((r) => r.json(), () => null);
  if (!idx?.data?.block) die(`no indexer at ${env.indexer}`);
  say(`devnet up: indexer block ${idx.data.block.height}`);
}

function build() {
  if (process.env.METIS_BIN) return resolve(process.env.METIS_BIN);
  say('metis: cargo build (default features, native included)');
  const r = spawnSync('cargo', ['build', '--message-format=json-render-diagnostics'], {
    cwd: repo,
    stdio: ['ignore', 'pipe', 'inherit'],
    maxBuffer: 256 * 1024 * 1024,
  });
  if (r.status !== 0) die('cargo build failed');
  const exe = r.stdout
    .toString()
    .split('\n')
    .filter(Boolean)
    .map((l) => JSON.parse(l))
    .find((m) => m.reason === 'compiler-artifact' && m.target?.name === 'metis' && m.executable)?.executable;
  if (!exe) die('cargo build reported no metis binary');
  return exe;
}

function wallet() {
  if (!existsSync(env.wallets)) die(`no wallets file at ${env.wallets}: set WALLETS`);
  const w = JSON.parse(readFileSync(env.wallets, 'utf8'))[env.wallet];
  if (!w?.seed) die(`wallet ${env.wallet} is not in ${env.wallets}`);
  return w;
}

/** Deploy a notary contract with the sidecar (the app never deploys). */
async function deploy(seed, tmp) {
  if (!existsSync(join(sidecarDir, 'node_modules'))) {
    if (spawnSync('npm', ['ci', '--no-fund', '--no-audit'], { cwd: sidecarDir, stdio: 'inherit' }).status !== 0) die('npm ci failed');
  }
  if (spawnSync('npm', ['run', 'build', '--silent'], { cwd: sidecarDir, stdio: ['ignore', 'ignore', 'inherit'] }).status !== 0) {
    die('sidecar build failed');
  }
  const child = spawn('node', [join(sidecarDir, 'dist', 'main.js')], { stdio: ['pipe', 'pipe', 'ignore'] });
  const waiting = new Map();
  let next = 1;
  createInterface({ input: child.stdout }).on('line', (line) => {
    const msg = JSON.parse(line);
    if (msg.id !== undefined) {
      waiting.get(msg.id)?.(msg);
      waiting.delete(msg.id);
    }
  });
  const call = (method, params = {}) =>
    new Promise((r) => {
      const id = next++;
      waiting.set(id, r);
      child.stdin.write(`${JSON.stringify({ jsonrpc: '2.0', id, method, params })}\n`);
    });
  const exited = new Promise((r) => child.on('exit', r));
  const init = await call('init', {
    networkId: 'undeployed',
    nodeUrl: env.node,
    indexerUrl: env.indexer,
    proofServerUrl: env.proofServer,
    dataDir: join(tmp, 'deploy-data'),
    seed,
  });
  if (init.error) die(`sidecar init: ${JSON.stringify(init.error)}`);
  say('deploying a notary contract with the sidecar');
  const dep = await call('deploy');
  await call('shutdown');
  await exited;
  if (dep.error) die(`deploy: ${JSON.stringify(dep.error)}`);
  return dep.result.contractAddress;
}

// ----- Metis -------------------------------------------------------------------

/** A throwaway Metis home: config dir, data dir, seed file. */
function home(tmp, name, seed) {
  const dir = join(tmp, name);
  const config = join(dir, 'config');
  const data = join(dir, 'data');
  mkdirSync(config, { recursive: true });
  mkdirSync(data, { recursive: true });
  const seedFile = join(dir, 'seed');
  writeFileSync(seedFile, seed, { mode: 0o600 });
  chmodSync(seedFile, 0o600);
  return { config, data, seedFile };
}

function writeSettings(h, notarize) {
  writeFileSync(join(h.config, 'settings.json'), JSON.stringify({ backup_automatic: false, notarize }, null, 2));
}

/** Devnet settings with the default backend; the sidecar's needs point nowhere. */
function devnetNotarize(contract) {
  return {
    enabled: true,
    network: 'undeployed',
    networks: {
      undeployed: {
        contract_address: contract,
        node_url: env.node,
        indexer_url: env.indexer,
        proof_server_url: CLOSED_PROOF_SERVER,
      },
    },
    node_path: MISSING_NODE,
  };
}

function metisEnv(h, { seedFile = true, extra = {} } = {}) {
  const e = {
    ...process.env,
    METIS_CONFIG_DIR: h.config,
    METIS_DATA_DIR: h.data,
    // Never reach the user's keyring.
    DBUS_SESSION_BUS_ADDRESS: 'unix:path=/nonexistent/metis-e2e-bus',
    RUST_LOG: 'warn',
    METIS_NODE: MISSING_NODE,
    ...extra,
  };
  delete e.METIS_DEV_SEED_FILE;
  delete e.METIS_SIDECAR;
  delete e.METIS_NOTARIZE_BACKEND;
  if (seedFile) e.METIS_DEV_SEED_FILE = h.seedFile;
  return e;
}

function metis(bin, h, args, opts) {
  const r = spawnSync(bin, args, { env: metisEnv(h, opts), encoding: 'utf8', cwd: h.data, timeout: 15 * 60 * 1000 });
  const res = { code: r.status, out: r.stdout ?? '', err: r.stderr ?? '' };
  outputs.push(res.out, res.err);
  return res;
}

async function addTask(bin, h, tmp, content) {
  const planify = join(tmp, `planify-${Date.now()}.json`);
  writeFileSync(
    planify,
    JSON.stringify({
      version: '2.0',
      date: new Date().toISOString(),
      labels: [],
      projects: [{ id: 'p1', name: 'Notarize app native e2e', color: 'blue', inbox_project: false, child_order: 1 }],
      sections: [],
      items: [{ id: `i${Date.now()}`, content, description: 'Notarized from the app path, native backend.', project_id: 'p1', priority: 1, child_order: 1 }],
    }),
  );
  const imp = metis(bin, h, ['import-planify', '--skip-existing', planify]);
  if (imp.code !== 0) die(`import-planify: ${imp.err}`);
  const { DatabaseSync } = await import('node:sqlite');
  const db = new DatabaseSync(join(h.data, 'metis.db'), { readOnly: true });
  const row = db.prepare('SELECT id FROM items WHERE content = ?').get(content);
  db.close();
  return row?.id;
}

async function rows(h) {
  const { DatabaseSync } = await import('node:sqlite');
  const db = new DatabaseSync(join(h.data, 'metis.db'), { readOnly: true });
  const r = db.prepare('SELECT id, item_id, status, tx_hash, block_height, error FROM notarizations ORDER BY id').all();
  db.close();
  return r;
}

const lastLines = (s, n = 3) => s.trim().split('\n').slice(-n).join(' / ');
const indent = (s) => s.trim().replace(/^/gm, '      ');

// ----- tests ---------------------------------------------------------------------

async function happyPath(bin, h, tmp) {
  const id = await addTask(bin, h, tmp, `Ship v1 (app native e2e ${new Date().toISOString()})`);
  check(Number.isInteger(id), 'task in the throwaway store', `id ${id}`);
  const proof = join(tmp, 'app-native.metis-proof.json');
  say('metis notarize --task (app path, default backend)');
  const t = Date.now();
  const n = metis(bin, h, ['notarize', '--task', String(id), '--out', proof]);
  const ms = Date.now() - t;
  console.log(indent(n.out));
  check(n.code === 0 && existsSync(proof), 'metis notarize --task through the app path', `${ms} ms${n.code === 0 ? '' : `; ${lastLines(n.err)}`}`);
  check(n.out.includes('(native backend)'), 'the native backend ran (the default)');
  check(n.out.includes('Proving…'), 'progress was reported (syncing, proving, submitted)');
  check(!/proof server|sidecar|node\.js/i.test(n.out + n.err), 'no proof server, sidecar or Node.js involved');
  const submitted = n.out.match(/submitted: transaction ([0-9a-f]{64})/)?.[1];
  if (!existsSync(proof)) return null;
  const p = JSON.parse(readFileSync(proof, 'utf8'));
  check(submitted === p.tx_hash, 'the submitted event carries the hash that landed', `${submitted} vs ${p.tx_hash}`);
  const row = (await rows(h)).find((r) => r.item_id === id);
  check(row?.status === 'confirmed' && row.tx_hash === p.tx_hash && row.block_height > 0, 'row is confirmed with the transaction', JSON.stringify(row));
  const v = metis(bin, h, ['verify-proof', '--indexer', env.indexer, proof]);
  console.log(indent(v.out));
  check(v.code === 0 && v.out.includes('✔ Valid.'), 'verify-proof: valid', `exit ${v.code}`);
  return { ms, proof: p };
}

async function crashAndResume(bin, h, tmp) {
  const id = await addTask(bin, h, tmp, `Crash test (app native e2e ${new Date().toISOString()})`);
  say('metis notarize --task, killed right after submission');
  const child = spawn(bin, ['notarize', '--task', String(id), '--out', join(tmp, 'crash.metis-proof.json')], {
    env: metisEnv(h),
    cwd: h.data,
    stdio: ['ignore', 'pipe', 'pipe'],
  });
  let out = '';
  let err = '';
  child.stderr.on('data', (d) => (err += d));
  const exited = new Promise((r) => child.on('exit', (code, signal) => r({ code, signal })));
  const hash = await new Promise((res) => {
    const timer = setTimeout(() => res(null), 10 * 60 * 1000);
    createInterface({ input: child.stdout }).on('line', (line) => {
      out += `${line}\n`;
      const m = line.match(/submitted: transaction ([0-9a-f]{64})/);
      if (m) {
        clearTimeout(timer);
        res(m[1]);
      }
    });
    exited.then(() => res(null));
  });
  child.kill('SIGKILL');
  const how = await exited;
  outputs.push(out, err);
  if (!check(hash !== null && how.signal === 'SIGKILL', 'killed after the submitted event', `tx ${hash}${hash ? '' : `; ${lastLines(err)}`}`)) return;
  let row = (await rows(h)).find((r) => r.item_id === id);
  check(row?.status === 'submitted' && row.tx_hash === hash, 'the row kept the transaction hash', JSON.stringify(row));

  say('metis notarize --resume until confirmed');
  const t = Date.now();
  let r;
  let runs = 0;
  for (let i = 0; i < 30; i++) {
    r = metis(bin, h, ['notarize', '--resume']);
    runs++;
    row = (await rows(h)).find((x) => x.item_id === id);
    if (row?.status === 'confirmed') break;
    await sleep(5000);
  }
  console.log(indent(r.out));
  check(
    row?.status === 'confirmed' && row.tx_hash === hash && row.block_height > 0,
    'resume confirms it through the indexer, same transaction',
    `${Date.now() - t} ms, ${runs} run(s); ${JSON.stringify(row)}`,
  );
  check(!r.out.includes('submitted: transaction'), 'resume sent no second transaction');
}

async function refusals(bin, tmp, seed, contract) {
  // Notarize off.
  const off = home(tmp, 'off', seed);
  writeSettings(off, { ...devnetNotarize(contract), enabled: false });
  const id = await addTask(bin, off, tmp, 'Off');
  const r1 = metis(bin, off, ['notarize', '--task', String(id)]);
  check(r1.code === 1 && r1.err.includes('Notarize is off'), 'Notarize off: refused, nothing started', lastLines(r1.err, 1));
  check((await rows(off)).length === 0, 'Notarize off: no row stored');

  // No contract set.
  const nc = home(tmp, 'nocontract', seed);
  const s = devnetNotarize(contract);
  delete s.networks.undeployed.contract_address;
  writeSettings(nc, s);
  const id2 = await addTask(bin, nc, tmp, 'No contract');
  const r2 = metis(bin, nc, ['notarize', '--task', String(id2)]);
  check(r2.code === 1 && r2.err.includes('no notary contract'), 'no contract: refused before storing', lastLines(r2.err, 1));
  check((await rows(nc)).length === 0, 'no contract: no row stored');

  // A contract address with nothing there.
  const bogus = home(tmp, 'bogus', seed);
  writeSettings(bogus, devnetNotarize('ab'.repeat(32)));
  const id3 = await addTask(bin, bogus, tmp, 'Bogus contract');
  const r3 = metis(bin, bogus, ['notarize', '--task', String(id3)]);
  const bogusRow = (await rows(bogus))[0];
  check(r3.code === 1 && /No notary contract for this network/.test(r3.err), 'unknown contract: NO_CONTRACT as advice', lastLines(r3.err, 1));
  check(bogusRow?.status === 'failed' && /No notary contract/.test(bogusRow.error ?? ''), 'unknown contract: row failed with the reason', JSON.stringify(bogusRow));

  // No keyring: no dev seed file and an unreachable D-Bus.
  const nk = home(tmp, 'nokeyring', seed);
  writeSettings(nk, devnetNotarize(contract));
  const id4 = await addTask(bin, nk, tmp, 'No keyring');
  const r4 = metis(bin, nk, ['notarize', '--task', String(id4)], { seedFile: false });
  check(r4.code === 1 && r4.err.includes('no OS keyring'), 'no keyring: clear error, nothing started', lastLines(r4.err, 1));
  check((await rows(nk)).length === 0, 'no keyring: no row stored');

  // The dev seed file is refused on Preview (and nothing is contacted).
  const pv = home(tmp, 'preview', seed);
  writeSettings(pv, { enabled: true, network: 'preview' });
  const id5 = await addTask(bin, pv, tmp, 'Preview');
  const r5 = metis(bin, pv, ['notarize', '--task', String(id5)]);
  check(r5.code === 1 && r5.err.includes('only honoured on the local devnet'), 'dev seed file refused on Preview', lastLines(r5.err, 1));

  // ZK parameters that can't be downloaded: an empty cache, an unreachable source.
  const pp = home(tmp, 'params', seed);
  writeSettings(pp, devnetNotarize(contract));
  const id6 = await addTask(bin, pp, tmp, 'No parameters');
  const emptyCache = join(tmp, 'empty-zk-params');
  mkdirSync(emptyCache, { recursive: true });
  const t = Date.now();
  const r6 = metis(bin, pp, ['notarize', '--task', String(id6)], {
    extra: { MIDNIGHT_PP: emptyCache, MIDNIGHT_PARAM_SOURCE: `${CLOSED_PROOF_SERVER}/` },
  });
  const paramsRow = (await rows(pp))[0];
  check(
    r6.code === 1 && r6.err.includes("parameters couldn't be downloaded") && r6.err.includes(emptyCache),
    'parameters unavailable: says so, and where they go',
    `${Date.now() - t} ms; ${lastLines(r6.err, 1)}`,
  );
  check(paramsRow?.status === 'failed' && !paramsRow.tx_hash, 'parameters unavailable: row failed, nothing sent', JSON.stringify({ status: paramsRow?.status, tx: paramsRow?.tx_hash }));
}

// ----- main --------------------------------------------------------------------

const tmp = mkdtempSync(join(tmpdir(), 'metis-e2e-app-native-'));
try {
  await health();
  const built = build();
  const bin = join(tmp, 'metis');
  copyFileSync(built, bin);
  chmodSync(bin, 0o755);
  const { seed, address } = wallet();
  say(`wallet ${env.wallet}: ${address}`);
  const contract = process.env.CONTRACT ?? (await deploy(seed, tmp));
  say(`contract ${contract}`);

  const h = home(tmp, 'main', seed);
  writeSettings(h, devnetNotarize(contract));
  const happy = await happyPath(bin, h, tmp);
  await crashAndResume(bin, h, tmp);
  await refusals(bin, tmp, seed, contract);
  check(!outputs.some((o) => o.includes(seed)), 'the seed appears in no output', `${outputs.length / 2} runs`);

  console.log('\nSummary');
  console.log(`  contract   ${contract}`);
  if (happy) console.log(`  app tx     ${happy.proof.tx_hash} (block ${happy.proof.block_height}), ${happy.ms} ms from start`);
  console.log(`  total      ${((Date.now() - t0) / 1000).toFixed(1)} s`);
  console.log(failures === 0 ? '\nALL PASSED' : `\n${failures} FAILED`);
} finally {
  if (process.env.KEEP_TMP) console.log(`kept ${tmp}`);
  else rmSync(tmp, { recursive: true, force: true });
}
process.exit(failures === 0 ? 0 : 1);
