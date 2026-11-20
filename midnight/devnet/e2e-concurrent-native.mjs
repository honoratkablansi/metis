#!/usr/bin/env node
// End-to-end test of phase B5's concurrency work (docs/NOTARIZE.md §9 "What
// B5 does") on the local devnet, app path, native backend:
//
//   WALLETS=/path/to/wallets.json WALLET=B node midnight/devnet/e2e-concurrent-native.mjs
//
// 1. Deploy a fresh notary in Rust (or use CONTRACT). A fresh contract is
//    the hard case: while it holds fewer than about 9 commitments, a call
//    built before another one lands no longer fits its declared gas, and
//    the node refuses it (no fee); Metis builds it again.
// 2. Two Metis processes, same wallet and data dir, notarize two tasks at
//    the same time. Both must land: the wallet's lock keeps them from
//    picking the same DUST, and the second rebuilds its call if the first
//    changed the contract meanwhile.
// 3. The race: one notarization (same snapshot and salt) sent by two
//    `metis notarize --resume` processes at once. The commitment must land
//    once; the other process must find that transaction and confirm the row
//    with it ("landed first"), not fail it.
// 4. The wallet state file is 0600 and holds no seed; the seed is in no
//    output.
//
// Environment (all optional): WALLETS, WALLET (default B), METIS_BIN,
// CONTRACT (skip the deploy), NODE_URL, INDEXER_URL, KEEP_TMP=1.

import { spawn, spawnSync } from 'node:child_process';
import { chmodSync, copyFileSync, existsSync, mkdirSync, mkdtempSync, readdirSync, readFileSync, rmSync, statSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { dirname, join, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';

const here = dirname(fileURLToPath(import.meta.url));
const repo = resolve(here, '..', '..');
const env = {
  wallets: process.env.WALLETS ?? join(here, 'wallets.json'),
  wallet: process.env.WALLET ?? 'B',
  node: process.env.NODE_URL ?? 'ws://127.0.0.1:19944',
  indexer: process.env.INDEXER_URL ?? 'http://127.0.0.1:18088/api/v4/graphql',
};
const CLOSED = 'http://127.0.0.1:9';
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
  console.error(`e2e-concurrent-native: ${msg}`);
  process.exit(2);
};
const outputs = [];
const lastLines = (s, n = 3) => s.trim().split('\n').slice(-n).join(' / ');
const indent = (s) => s.trim().replace(/^/gm, '      ');

function build() {
  if (process.env.METIS_BIN) return resolve(process.env.METIS_BIN);
  say('metis: cargo build');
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

async function gql(query, variables = {}) {
  return fetch(env.indexer, {
    method: 'POST',
    headers: { 'content-type': 'application/json' },
    body: JSON.stringify({ query, variables }),
  }).then((r) => r.json(), () => null);
}

function home(tmp, seed) {
  const config = join(tmp, 'config');
  const data = join(tmp, 'data');
  mkdirSync(config, { recursive: true });
  mkdirSync(data, { recursive: true });
  const seedFile = join(tmp, 'seed');
  writeFileSync(seedFile, seed, { mode: 0o600 });
  chmodSync(seedFile, 0o600);
  const devConfig = join(tmp, 'dev-config.json');
  writeFileSync(devConfig, JSON.stringify({ networkId: 'undeployed', nodeUrl: env.node, indexerUrl: env.indexer, seed }), { mode: 0o600 });
  return { config, data, seedFile, devConfig };
}

function settings(h, contract) {
  writeFileSync(
    join(h.config, 'settings.json'),
    JSON.stringify({
      backup_automatic: false,
      notarize: {
        enabled: true,
        network: 'undeployed',
        networks: { undeployed: { contract_address: contract, node_url: env.node, indexer_url: env.indexer, proof_server_url: CLOSED } },
        node_path: MISSING_NODE,
      },
    }),
  );
}

function metisEnv(h, extra = {}) {
  const e = {
    ...process.env,
    METIS_CONFIG_DIR: h.config,
    METIS_DATA_DIR: h.data,
    DBUS_SESSION_BUS_ADDRESS: 'unix:path=/nonexistent/metis-e2e-bus',
    RUST_LOG: 'info',
    METIS_NODE: MISSING_NODE,
    METIS_DEV_SEED_FILE: h.seedFile,
    ...extra,
  };
  delete e.METIS_SIDECAR;
  delete e.METIS_NOTARIZE_BACKEND;
  return e;
}

function metis(bin, h, args, extra) {
  const r = spawnSync(bin, args, { env: metisEnv(h, extra), encoding: 'utf8', cwd: h.data, timeout: 15 * 60 * 1000 });
  const res = { code: r.status, out: r.stdout ?? '', err: r.stderr ?? '' };
  outputs.push(res.out, res.err);
  return res;
}

/** Start Metis without waiting. */
function start(bin, h, args) {
  const child = spawn(bin, args, { env: metisEnv(h), cwd: h.data, stdio: ['ignore', 'pipe', 'pipe'] });
  let out = '';
  let err = '';
  child.stdout.on('data', (d) => (out += d));
  child.stderr.on('data', (d) => (err += d));
  return new Promise((r) =>
    child.on('exit', (code) => {
      outputs.push(out, err);
      r({ code, out, err });
    }),
  );
}

async function db(h, sql, ...params) {
  const { DatabaseSync } = await import('node:sqlite');
  const d = new DatabaseSync(join(h.data, 'metis.db'));
  const r = sql.trim().toUpperCase().startsWith('SELECT') ? d.prepare(sql).all(...params) : d.prepare(sql).run(...params);
  d.close();
  return r;
}

async function addTasks(bin, h, tmp, names) {
  const planify = join(tmp, `planify-${Date.now()}.json`);
  const stampNow = Date.now();
  writeFileSync(
    planify,
    JSON.stringify({
      version: '2.0',
      date: new Date().toISOString(),
      labels: [],
      projects: [{ id: 'p1', name: 'Concurrent native e2e', color: 'blue', inbox_project: false, child_order: 1 }],
      sections: [],
      items: names.map((n, i) => ({ id: `i${stampNow}-${i}`, content: `${n} ${stampNow}`, description: '', project_id: 'p1', priority: 1, child_order: i + 1 })),
    }),
  );
  const imp = metis(bin, h, ['import-planify', '--skip-existing', planify]);
  if (imp.code !== 0) die(`import-planify: ${imp.err}`);
  const ids = [];
  for (const n of names) ids.push((await db(h, 'SELECT id FROM items WHERE content = ?', `${n} ${stampNow}`))[0]?.id);
  return ids;
}

const tmp = mkdtempSync(join(tmpdir(), 'metis-e2e-concurrent-'));
try {
  const idx = await gql('{ block { height } }');
  if (!idx?.data?.block) die(`no indexer at ${env.indexer}`);
  const bin = join(tmp, 'metis');
  copyFileSync(build(), bin);
  chmodSync(bin, 0o755);
  if (!existsSync(env.wallets)) die(`no wallets file at ${env.wallets}`);
  const { seed } = JSON.parse(readFileSync(env.wallets, 'utf8'))[env.wallet] ?? die(`no wallet ${env.wallet}`);
  const h = home(tmp, seed);

  // 1. A fresh contract.
  let contract = process.env.CONTRACT;
  if (!contract) {
    say('deploying a fresh notary in Rust');
    const d = metis(bin, h, ['notarize', '--native', '--dev-config', h.devConfig, '--deploy']);
    contract = d.out.match(/✔ deployed notary contract ([0-9a-f]{64})/)?.[1];
    if (!check(d.code === 0 && Boolean(contract), 'fresh notary deployed', contract ?? lastLines(d.err))) die('deploy failed');
  }
  settings(h, contract);

  // 2. Two notarizations at once, same wallet, same data dir.
  const [a, b] = await addTasks(bin, h, tmp, ['Concurrent A', 'Concurrent B']);
  say('two `metis notarize --task` processes at once');
  let t = Date.now();
  const [ra, rb] = await Promise.all([
    start(bin, h, ['notarize', '--task', String(a), '--out', join(tmp, 'a.metis-proof.json')]),
    start(bin, h, ['notarize', '--task', String(b), '--out', join(tmp, 'b.metis-proof.json')]),
  ]);
  const both = Date.now() - t;
  for (const [n, r] of [['A', ra], ['B', rb]]) console.log(indent(`${n}: exit ${r.code}\n${r.out}\n${r.err.split('\n').filter((l) => /building it again|waiting for it|✘|error/i.test(l)).join('\n')}`));
  check(ra.code === 0 && rb.code === 0, 'both concurrent notarizations confirmed', `${both} ms for both`);
  const rows2 = await db(h, 'SELECT item_id, status, tx_hash FROM notarizations WHERE item_id IN (?, ?)', a, b);
  check(rows2.length === 2 && rows2.every((r) => r.status === 'confirmed') && rows2[0].tx_hash !== rows2[1].tx_hash, 'two confirmed rows, two transactions', JSON.stringify(rows2));
  const rebuilt = /building it again/.test(ra.err + rb.err);
  const waited = /waiting for it/.test(ra.err + rb.err);
  console.log(`      (the second call ${rebuilt ? 'was rebuilt on the new contract state' : 'needed no rebuild'}; ${waited ? 'one waited for booked DUST' : 'free DUST was enough'})`);
  for (const p of ['a', 'b']) {
    const v = metis(bin, h, ['verify-proof', '--indexer', env.indexer, join(tmp, `${p}.metis-proof.json`)]);
    check(v.code === 0 && v.out.includes('✔ Valid.'), `verify-proof ${p.toUpperCase()}: valid`, `exit ${v.code}`);
  }

  // 3. The race: one pending notarization resent by two processes.
  const [c] = await addTasks(bin, h, tmp, ['Race']);
  const emptyCache = join(tmp, 'empty-zk-params');
  mkdirSync(emptyCache, { recursive: true });
  // A notarization that fails before anything is sent (the DUST keys can't be
  // fetched), then marked pending again, as Retry does in the app.
  const f = metis(bin, h, ['notarize', '--task', String(c)], { MIDNIGHT_PP: emptyCache, MIDNIGHT_PARAM_SOURCE: `${CLOSED}/` });
  const [row] = await db(h, 'SELECT id, status, tx_hash, commitment FROM notarizations WHERE item_id = ?', c);
  check(f.code === 1 && row?.status === 'failed' && !row.tx_hash, 'a race row stored, nothing sent', row?.status);
  await db(h, "UPDATE notarizations SET status = 'pending', error = NULL WHERE id = ?", row.id);
  say('two `metis notarize --resume` processes send the same commitment');
  t = Date.now();
  const [r1, r2] = await Promise.all([start(bin, h, ['notarize', '--resume']), start(bin, h, ['notarize', '--resume'])]);
  const raceMs = Date.now() - t;
  for (const [n, r] of [['1', r1], ['2', r2]]) console.log(indent(`${n}: exit ${r.code}\n${r.out}\n${r.err.split('\n').filter((l) => /landed first|building it again|✘|error/i.test(l)).join('\n')}`));
  const [after] = await db(h, 'SELECT status, tx_hash, block_height FROM notarizations WHERE id = ?', row.id);
  check(after?.status === 'confirmed' && /^[0-9a-f]{64}$/.test(after.tx_hash ?? ''), 'the race row is confirmed', `${raceMs} ms; ${JSON.stringify(after)}`);
  const lost = /landed first/.test(r1.err + r2.err + r1.out + r2.out);
  const submittedHashes = new Set([...(r1.out + r2.out).matchAll(/submitted: transaction ([0-9a-f]{64})/g)].map((m) => m[1]));
  check(lost || submittedHashes.size === 1, 'the loser found the winning transaction ("landed first"), or the membership check stopped it first', lost ? 'landed first' : `${submittedHashes.size} submitted`);
  const tx = await gql('query($h: HexEncoded!) { transactions(offset: {hash: $h}) { ... on RegularTransaction { transactionResult { status } } } }', { h: after?.tx_hash });
  check(tx?.data?.transactions?.[0]?.transactionResult?.status === 'SUCCESS', 'the row holds the transaction that succeeded');
  console.log(`      (transactions submitted for the race commitment: ${submittedHashes.size})`);

  // 4. The state file.
  const dir = join(h.data, 'midnight', 'undeployed');
  const file = readdirSync(dir).find((n) => n.startsWith('native-wallet-') && n.endsWith('.json'));
  const mode = file ? statSync(join(dir, file)).mode & 0o777 : 0;
  const text = file ? readFileSync(join(dir, file), 'utf8') : '';
  check(Boolean(file) && mode === 0o600 && !text.includes(seed), 'wallet state file is 0600 and holds no seed', `${file} ${mode.toString(8)}, ${text.length} bytes`);
  check(!outputs.some((o) => o.includes(seed)), 'the seed appears in no output', `${outputs.length / 2} runs`);

  console.log('\nSummary');
  console.log(`  contract   ${contract}`);
  console.log(`  both       ${both} ms (two notarizations, two processes)`);
  console.log(`  race       ${raceMs} ms`);
  console.log(`  total      ${((Date.now() - t0) / 1000).toFixed(1)} s`);
  console.log(failures === 0 ? '\nALL PASSED' : `\n${failures} FAILED`);
} finally {
  if (process.env.KEEP_TMP) console.log(`kept ${tmp} (it holds a seed: delete it)`);
  else rmSync(tmp, { recursive: true, force: true });
}
process.exit(failures === 0 ? 0 : 1);
