#!/usr/bin/env node
// End-to-end test of Notarize option B (docs/NOTARIZE.md, "Option B") on the
// local devnet: `metis notarize --native`, in-process Rust, no sidecar and no
// proof server on the notarize path.
//
//   WALLETS=/path/to/wallets.json WALLET=B node midnight/devnet/e2e-native.mjs
//
// 1. `metis notarize --native --wallet`: the address derived from the seed
//    must be the wallet's address in the wallets file, and it must hold DUST.
// 2. A throwaway METIS_DATA_DIR with one imported task; `metis notarize
//    --native` notarizes it; then `metis verify-proof` against the devnet
//    indexer must say ✔ Valid with the real block. A tampered proof, a
//    never-submitted commitment and an unknown transaction must fail.
//
// The notary contract comes from CONTRACT (hex address), or is deployed first
// with the sidecar (that one step needs Node and the proof server).
//
// Environment (all optional):
//   WALLETS           wallets file (default midnight/devnet/wallets.json)
//   WALLET            which wallet to use (default B)
//   CONTRACT          an already deployed notary contract (skips the deploy)
//   METIS_BIN         a metis binary with the `native` feature (a default feature since B1);
//                     default: `cargo build --features native`, then the binary it reports
//   NODE_URL          default ws://127.0.0.1:19944
//   INDEXER_URL       default http://127.0.0.1:18088/api/v4/graphql
//   PROOF_SERVER_URL  default http://127.0.0.1:16300 (deploy only)
//   KEEP_TMP=1        keep the temporary directory

import { spawn, spawnSync } from 'node:child_process';
import { createHash, randomBytes } from 'node:crypto';
import { chmodSync, copyFileSync, existsSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from 'node:fs';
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

const t0 = Date.now();
const say = (msg) => console.log(`[${((Date.now() - t0) / 1000).toFixed(1).padStart(6)} s] ${msg}`);
let failures = 0;
const check = (ok, what, detail = '') => {
  console.log(`${ok ? 'PASS' : 'FAIL'}  ${what}${detail ? `: ${detail}` : ''}`);
  if (!ok) failures++;
  return ok;
};
const die = (msg) => {
  console.error(`e2e-native: ${msg}`);
  process.exit(2);
};

function build() {
  if (process.env.METIS_BIN) return resolve(process.env.METIS_BIN);
  say('metis: cargo build --features native');
  const r = spawnSync('cargo', ['build', '--features', 'native', '--message-format=json-render-diagnostics'], {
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

/** Deploy a notary contract with the sidecar (the only Node step). */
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
    waiting.get(msg.id)?.(msg);
  });
  const call = (method, params = {}) =>
    new Promise((r) => {
      const id = next++;
      waiting.set(id, r);
      child.stdin.write(`${JSON.stringify({ jsonrpc: '2.0', id, method, params })}\n`);
    });
  const init = await call('init', {
    networkId: 'undeployed',
    nodeUrl: env.node,
    indexerUrl: env.indexer,
    proofServerUrl: env.proofServer,
    dataDir: join(tmp, 'sidecar-data'),
    seed,
  });
  if (init.error) die(`sidecar init: ${JSON.stringify(init.error)}`);
  for (;;) {
    const s = await call('status');
    if (s.error) die(`sidecar status: ${JSON.stringify(s.error)}`);
    if (s.result.synced) break;
    await new Promise((r) => setTimeout(r, 500));
  }
  const dep = await call('deploy');
  await call('shutdown');
  if (dep.error) die(`deploy: ${JSON.stringify(dep.error)}`);
  return dep.result.contractAddress;
}

function metis(bin, dataDir, args) {
  const r = spawnSync(bin, args, { env: { ...process.env, METIS_DATA_DIR: dataDir }, encoding: 'utf8' });
  return { code: r.status, out: r.stdout, err: r.stderr };
}

const tmp = mkdtempSync(join(tmpdir(), 'metis-e2e-native-'));
try {
  const built = build();
  // The cargo target dir may be shared: use a private copy.
  const bin = join(tmp, 'metis');
  copyFileSync(built, bin);
  chmodSync(bin, 0o755);
  const { seed, address } = wallet();
  say(`wallet ${env.wallet}: ${address}`);

  let contract = process.env.CONTRACT?.replace(/^0x/, '').toLowerCase();
  if (!contract) {
    say('deploying a notary contract with the sidecar');
    contract = await deploy(seed, tmp);
  }
  say(`contract ${contract}`);

  const dataDir = join(tmp, 'metis-data');
  const config = join(tmp, 'dev-config.json');
  writeFileSync(
    config,
    JSON.stringify({ networkId: 'undeployed', nodeUrl: env.node, indexerUrl: env.indexer, contractAddress: contract, seed }),
    { mode: 0o600 },
  );

  // 1. Keys and DUST from the chain.
  let t = Date.now();
  const w = metis(bin, dataDir, ['notarize', '--native', '--dev-config', config, '--wallet']);
  const walletMs = Date.now() - t;
  console.log(w.out.trim().replace(/^/gm, '      '));
  check(w.code === 0 && w.out.includes(`wallet      ${address}`), 'derived address matches the wallets file', `${walletMs} ms`);
  const dust = /DUST\s+(\d+) SPECK/.exec(w.out)?.[1];
  check(dust !== undefined && BigInt(dust) > 0n, 'wallet holds DUST, from the indexer', `${dust} SPECK`);

  // 2. Notarize a task.
  const content = `Ship v1 (native e2e ${new Date().toISOString()})`;
  const planify = join(tmp, 'planify.json');
  writeFileSync(
    planify,
    JSON.stringify({
      version: '2.0',
      date: new Date().toISOString(),
      labels: [],
      projects: [{ id: 'p1', name: 'Notarize native e2e', color: 'blue', inbox_project: false, child_order: 1 }],
      sections: [],
      items: [{ id: 'i1', content, description: 'An in-process notarization.', project_id: 'p1', priority: 1, child_order: 1 }],
    }),
  );
  const imp = metis(bin, dataDir, ['import-planify', planify]);
  check(imp.code === 0, 'metis import-planify', imp.out.trim() || imp.err.trim());
  const { DatabaseSync } = await import('node:sqlite');
  const db = new DatabaseSync(join(dataDir, 'metis.db'), { readOnly: true });
  const id = db.prepare('SELECT id FROM items WHERE content = ?').get(content)?.id;
  db.close();
  if (!check(Number.isInteger(id), 'task in the throwaway store', `id ${id}`)) throw new Error('no task');

  const proof = join(tmp, 'task.metis-proof.json');
  say('metis notarize --native');
  t = Date.now();
  const n = metis(bin, dataDir, ['notarize', '--task', String(id), '--native', '--dev-config', config, '--out', proof]);
  const notarizeMs = Date.now() - t;
  console.log(n.out.trim().replace(/^/gm, '      '));
  check(n.code === 0 && existsSync(proof), 'metis notarize --native', `${notarizeMs} ms${n.code === 0 ? '' : `; ${n.err.trim()}`}`);
  check(!(n.out + n.err + w.out + w.err).includes(seed), 'the seed never appears in metis output');

  const p = JSON.parse(readFileSync(proof, 'utf8'));
  check(p.network === 'undeployed' && p.contract === contract && /^[0-9a-f]{64}$/.test(p.tx_hash), 'proof file carries network, contract and transaction');
  const db2 = new DatabaseSync(join(dataDir, 'metis.db'), { readOnly: true });
  const row = db2.prepare('SELECT status, tx_hash FROM notarizations WHERE item_id = ?').get(id);
  db2.close();
  check(row?.status === 'confirmed' && row.tx_hash === p.tx_hash, 'notarizations row is confirmed with the transaction', JSON.stringify(row));

  const v = metis(bin, dataDir, ['verify-proof', '--indexer', env.indexer, proof]);
  console.log(v.out.trim().replace(/^/gm, '      '));
  check(v.code === 0 && v.out.includes('✔ Valid.') && v.out.includes(`block ${p.block_height}`), 'verify-proof: valid, with the real block', `exit ${v.code}`);
  check(!v.out.includes('Note:'), 'verify-proof: block and time in the file match the indexer');

  // Negative 1: tampered snapshot.
  const tampered = join(tmp, 'tampered.metis-proof.json');
  const snap = Buffer.from(p.snapshot, 'base64').toString('utf8').replace('Ship v1', 'Ship v2');
  writeFileSync(tampered, JSON.stringify({ ...p, snapshot: Buffer.from(snap).toString('base64') }));
  const vt = metis(bin, dataDir, ['verify-proof', '--indexer', env.indexer, tampered]);
  check(vt.code === 1 && vt.err.includes("don't match the commitment"), 'verify-proof: tampered snapshot is invalid', vt.err.trim());

  // Negative 2: a self-consistent proof whose commitment was never submitted.
  const salt = randomBytes(32);
  const domain = Buffer.alloc(32);
  domain.write('metis:notary:v1', 'utf8');
  const digest = createHash('sha256').update(Buffer.from(p.snapshot, 'base64')).digest();
  const absentCommitment = createHash('sha256').update(Buffer.concat([salt, domain, digest])).digest('hex');
  const absent = join(tmp, 'absent.metis-proof.json');
  writeFileSync(absent, JSON.stringify({ ...p, salt: salt.toString('hex'), commitment: absentCommitment }));
  const va = metis(bin, dataDir, ['verify-proof', '--indexer', env.indexer, absent]);
  check(va.code === 1 && va.err.includes('the commitment is not in contract'), 'verify-proof: never-submitted commitment is not in the state', va.err.trim());

  // Negative 3: a transaction the indexer doesn't know.
  const unknown = join(tmp, 'unknown-tx.metis-proof.json');
  writeFileSync(unknown, JSON.stringify({ ...p, tx_hash: randomBytes(32).toString('hex') }));
  const vu = metis(bin, dataDir, ['verify-proof', '--indexer', env.indexer, unknown]);
  check(vu.code === 1 && vu.err.includes('no transaction'), 'verify-proof: unknown transaction is not found', vu.err.trim());

  console.log('\nSummary');
  console.log(`  contract        ${contract}`);
  console.log(`  metis tx        ${p.tx_hash} (block ${p.block_height}, ${new Date(p.block_time_ms).toISOString()})`);
  console.log(`  wallet check    ${walletMs} ms`);
  console.log(`  metis notarize  ${notarizeMs} ms (process start, sync, build, prove, submit, inclusion)`);
  console.log(failures === 0 ? '\nALL PASSED' : `\n${failures} FAILED`);
} finally {
  if (process.env.KEEP_TMP) console.log(`kept ${tmp}`);
  else rmSync(tmp, { recursive: true, force: true });
}
process.exit(failures === 0 ? 0 : 1);
