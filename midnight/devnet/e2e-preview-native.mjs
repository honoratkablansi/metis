#!/usr/bin/env node
// Opt-in end-to-end test of the native backend on Midnight Preview (phase
// B3, docs/NOTARIZE.md §9 "What B3 does"). It spends real Preview DUST from
// a test wallet, so it only runs when PREVIEW_WALLET names a wallets file
// with key "P" (a funded wallet registered for DUST).
//
//   PREVIEW_WALLET=/path/to/preview-wallet.json node midnight/devnet/e2e-preview-native.mjs
//
// It deploys nothing: it uses CONTRACT, or Metis's built-in Preview notary.
// 1. `--native --dev-config <P> --on-public-network --wallet` from an empty
//    data dir (a full DUST sync, timed, and the saved state's size), then
//    again (a resumed sync, timed). The wallet must hold DUST.
// 2. A dev config for Preview is refused without `--on-public-network`.
// 3. Notarize COUNT tasks (default 1) through the development path, and
//    one through the app path (settings.json with only `network: preview`,
//    so the built-in contract and endpoints are used; the seed file is let
//    through by the test-only METIS_DEV_SEED_FILE_ON_PUBLIC_NETWORK=preview).
// 4. `metis verify-proof` on each proof against Preview's public indexer:
//    ✔ Valid; a tampered proof is invalid.
// 5. The seed appears in no output.
//
// Environment: PREVIEW_WALLET (required), CONTRACT, COUNT, METIS_BIN, KEEP_TMP=1.

import { spawnSync } from 'node:child_process';
import { chmodSync, copyFileSync, existsSync, mkdirSync, mkdtempSync, readdirSync, readFileSync, rmSync, statSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { dirname, join, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';

const here = dirname(fileURLToPath(import.meta.url));
const repo = resolve(here, '..', '..');
const NODE = 'https://rpc.preview.midnight.network';
const INDEXER = 'https://indexer.preview.midnight.network/api/v4/graphql';
const count = Number(process.env.COUNT ?? 1);

const t0 = Date.now();
const say = (msg) => console.log(`[${((Date.now() - t0) / 1000).toFixed(1).padStart(6)} s] ${msg}`);
let failures = 0;
const check = (ok, what, detail = '') => {
  console.log(`${ok ? 'PASS' : 'FAIL'}  ${what}${detail ? `: ${detail}` : ''}`);
  if (!ok) failures++;
  return ok;
};
const die = (msg) => {
  console.error(`e2e-preview-native: ${msg}`);
  process.exit(2);
};
const outputs = [];
const indent = (s) => s.trim().replace(/^/gm, '      ');
const lastLines = (s, n = 3) => s.trim().split('\n').slice(-n).join(' / ');

if (!process.env.PREVIEW_WALLET) {
  console.log('e2e-preview-native: skipped (set PREVIEW_WALLET to a wallets file with key "P")');
  process.exit(0);
}
const wallet = JSON.parse(readFileSync(process.env.PREVIEW_WALLET, 'utf8')).P ?? die('no key "P" in PREVIEW_WALLET');
const seed = wallet.seed;

function build() {
  if (process.env.METIS_BIN) return resolve(process.env.METIS_BIN);
  say('metis: cargo build --release');
  const r = spawnSync('cargo', ['build', '--release', '--message-format=json-render-diagnostics'], {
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
  return exe ?? die('cargo build reported no metis binary');
}

const tmp = mkdtempSync(join(tmpdir(), 'metis-e2e-preview-'));
const config = join(tmp, 'config');
const data = join(tmp, 'data');
mkdirSync(config, { recursive: true });
mkdirSync(data, { recursive: true });
const seedFile = join(tmp, 'seed');
writeFileSync(seedFile, seed, { mode: 0o600 });
chmodSync(seedFile, 0o600);

function metis(bin, args, extra = {}) {
  const env = {
    ...process.env,
    METIS_CONFIG_DIR: config,
    METIS_DATA_DIR: data,
    DBUS_SESSION_BUS_ADDRESS: 'unix:path=/nonexistent/metis-e2e-bus',
    RUST_LOG: 'warn',
  };
  delete env.METIS_DEV_SEED_FILE;
  delete env.METIS_DEV_SEED_FILE_ON_PUBLIC_NETWORK;
  delete env.METIS_NOTARIZE_BACKEND;
  Object.assign(env, extra);
  const r = spawnSync(bin, args, { env, encoding: 'utf8', cwd: data, timeout: 20 * 60 * 1000 });
  const res = { code: r.status, out: r.stdout ?? '', err: r.stderr ?? '' };
  outputs.push(res.out, res.err);
  return res;
}

async function addTask(bin, content) {
  const planify = join(tmp, `planify-${Date.now()}.json`);
  writeFileSync(
    planify,
    JSON.stringify({
      version: '2.0',
      date: new Date().toISOString(),
      labels: [],
      projects: [{ id: 'p1', name: 'Preview e2e', color: 'blue', inbox_project: false, child_order: 1 }],
      sections: [],
      items: [{ id: `i${Date.now()}`, content, description: 'Notarized on Midnight Preview by the built-in wallet.', project_id: 'p1', priority: 1, child_order: 1 }],
    }),
  );
  if (metis(bin, ['import-planify', '--skip-existing', planify]).code !== 0) die('import-planify failed');
  const { DatabaseSync } = await import('node:sqlite');
  const db = new DatabaseSync(join(data, 'metis.db'), { readOnly: true });
  const row = db.prepare('SELECT id FROM items WHERE content = ?').get(content);
  db.close();
  return row?.id;
}

function verify(bin, proof, label) {
  const v = metis(bin, ['verify-proof', proof]);
  console.log(indent(v.out + v.err));
  check(v.code === 0 && v.out.includes('✔ Valid.') && v.out.includes('on Midnight preview'), `verify-proof ${label}: valid on Preview`, `exit ${v.code}`);
  const p = JSON.parse(readFileSync(proof, 'utf8'));
  const tampered = join(tmp, `tampered-${label}.json`);
  writeFileSync(tampered, JSON.stringify({ ...p, snapshot: Buffer.from(`${Buffer.from(p.snapshot, 'base64')} `).toString('base64') }));
  const t = metis(bin, ['verify-proof', tampered]);
  check(t.code === 1, `verify-proof ${label}: a tampered copy is invalid`, lastLines(t.err, 1));
  return p;
}

const timings = {};
try {
  const bin = join(tmp, 'metis');
  copyFileSync(build(), bin);
  chmodSync(bin, 0o755);
  const dev = join(tmp, 'dev-config.json');
  const contract = process.env.CONTRACT;
  writeFileSync(dev, JSON.stringify({ networkId: 'preview', nodeUrl: NODE, indexerUrl: INDEXER, ...(contract ? { contractAddress: contract } : {}), seed }), { mode: 0o600 });

  // 1. Full sync, then resumed.
  const refused = metis(bin, ['notarize', '--native', '--dev-config', dev, '--wallet']);
  check(refused.code === 1 && refused.err.includes('--on-public-network'), 'a Preview dev config is refused without --on-public-network');
  let t = Date.now();
  const full = metis(bin, ['notarize', '--native', '--dev-config', dev, '--on-public-network', '--wallet']);
  timings.full = Date.now() - t;
  console.log(indent(full.out));
  const state = readdirSync(join(data, 'midnight', 'preview')).find((n) => n.endsWith('.json'));
  const size = state ? statSync(join(data, 'midnight', 'preview', state)).size : 0;
  check(full.code === 0 && full.out.includes(wallet.address), 'full DUST sync of the Preview wallet', `${timings.full} ms, state ${size} bytes${full.code === 0 ? '' : `; ${lastLines(full.err)}`}`);
  t = Date.now();
  const resumed = metis(bin, ['notarize', '--native', '--dev-config', dev, '--on-public-network', '--wallet']);
  timings.resumed = Date.now() - t;
  const dust = BigInt(resumed.out.match(/^DUST\s+(\d+) SPECK/m)?.[1] ?? '0');
  check(resumed.code === 0 && dust > 0n, 'resumed sync; the wallet holds DUST', `${timings.resumed} ms, ${dust} SPECK`);

  // 2-4. Notarize through the development path (the dev config names no
  // contract unless CONTRACT is set: Metis's built-in Preview notary), then
  // the app path.
  const proofs = [];
  for (let i = 1; i <= count; i++) {
    const id = await addTask(bin, `Preview dev path ${i} (${new Date().toISOString()})`);
    const proof = join(tmp, `dev-${i}.metis-proof.json`);
    say(`notarize ${i}/${count} (development path)`);
    t = Date.now();
    const n = metis(bin, ['notarize', '--task', String(id), '--native', '--dev-config', dev, '--on-public-network', '--out', proof]);
    const ms = Date.now() - t;
    console.log(indent(n.out));
    if (check(n.code === 0 && existsSync(proof), `notarized ${i} (development path)`, `${ms} ms${n.code === 0 ? '' : `; ${lastLines(n.err)}`}`)) {
      proofs.push(verify(bin, proof, `dev-${i}`));
    }
  }

  writeFileSync(join(config, 'settings.json'), JSON.stringify({ backup_automatic: false, notarize: { enabled: true, network: 'preview', ...(contract ? { networks: { preview: { contract_address: contract } } } : {}) } }));
  const id = await addTask(bin, `Preview app path (${new Date().toISOString()})`);
  const proof = join(tmp, 'app.metis-proof.json');
  say('notarize through the app path (settings: network preview only)');
  t = Date.now();
  const app = metis(bin, ['notarize', '--task', String(id), '--out', proof], { METIS_DEV_SEED_FILE: seedFile, METIS_DEV_SEED_FILE_ON_PUBLIC_NETWORK: 'preview' });
  timings.app = Date.now() - t;
  console.log(indent(app.out));
  if (check(app.code === 0 && existsSync(proof) && app.out.includes('(native backend)'), 'notarized through the app path on Preview', `${timings.app} ms${app.code === 0 ? '' : `; ${lastLines(app.err)}`}`)) {
    proofs.push(verify(bin, proof, 'app'));
  }
  const noOverride = metis(bin, ['notarize', '--task', String(id)], { METIS_DEV_SEED_FILE: seedFile });
  check(noOverride.code === 1 && noOverride.err.includes('only honoured on the local devnet'), 'without the test-only override the seed file stays refused on Preview');

  check(!outputs.some((o) => o.includes(seed)), 'the seed appears in no output', `${outputs.length / 2} runs`);
  console.log('\nSummary');
  for (const p of proofs) console.log(`  ${p.tx_hash} block ${p.block_height} contract ${p.contract}`);
  console.log(`  full sync ${timings.full} ms, state ${size} bytes; resumed ${timings.resumed} ms; app path ${timings.app} ms`);
  console.log(`  total ${((Date.now() - t0) / 1000).toFixed(1)} s`);
  console.log(failures === 0 ? '\nALL PASSED' : `\n${failures} FAILED`);
} finally {
  if (process.env.KEEP_TMP) console.log(`kept ${tmp} (it holds a seed: delete it)`);
  else rmSync(tmp, { recursive: true, force: true });
}
process.exit(failures === 0 ? 0 : 1);
