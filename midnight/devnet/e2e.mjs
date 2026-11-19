#!/usr/bin/env node
// End-to-end test of Notarize against the local devnet (docs/NOTARIZE.md §9 N2).
//
//   WALLETS=/path/to/wallets.json node midnight/devnet/e2e.mjs
//
// 1. The sidecar, spawned as a child process the way Metis runs it: init with
//    a funded devnet wallet, deploy a notary contract, notarize a commitment,
//    notarize it again (must answer alreadyNotarized).
// 2. Metis itself: a throwaway METIS_DATA_DIR with one imported task,
//    `metis notarize --dev-sidecar` (N0's prepare + the sidecar + the stored
//    row), then `metis verify-proof` against the devnet indexer: valid. A
//    tampered proof and a never-submitted commitment must fail.
//
// Environment (all optional):
//   WALLETS           wallets file from fund-wallets.sh (default midnight/devnet/wallets.json)
//   WALLET            which wallet to use (default A)
//   METIS_BIN         a built metis binary; default: `cargo build`, then the binary it reports
//   NODE_URL          default ws://127.0.0.1:19944
//   INDEXER_URL       default http://127.0.0.1:18088/api/v4/graphql
//   PROOF_SERVER_URL  default http://127.0.0.1:16300
//   SIDECAR_MAIN      the sidecar's main.js to run (e.g. midnight/sidecar/bundle/main.js
//                     from `npm run bundle`); default: `npm run build`, then dist/main.js
//   SIDECAR_ONLY=1    run only part 1 (no cargo build, no Metis)
//   KEEP_TMP=1        keep the temporary directory

import { spawn, spawnSync } from 'node:child_process';
import { createHash, randomBytes } from 'node:crypto';
import { copyFileSync, chmodSync, existsSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { dirname, join, resolve } from 'node:path';
import { createInterface } from 'node:readline';
import { fileURLToPath } from 'node:url';

const here = dirname(fileURLToPath(import.meta.url));
const repo = resolve(here, '..', '..');
const sidecarDir = join(repo, 'midnight', 'sidecar');
const sidecarMain = process.env.SIDECAR_MAIN ? resolve(process.env.SIDECAR_MAIN) : join(sidecarDir, 'dist', 'main.js');
const sidecarOnly = process.env.SIDECAR_ONLY === '1';
const env = {
  wallets: process.env.WALLETS ?? join(here, 'wallets.json'),
  wallet: process.env.WALLET ?? 'A',
  node: process.env.NODE_URL ?? 'ws://127.0.0.1:19944',
  indexer: process.env.INDEXER_URL ?? 'http://127.0.0.1:18088/api/v4/graphql',
  proofServer: process.env.PROOF_SERVER_URL ?? 'http://127.0.0.1:16300',
};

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
  console.error(`e2e: ${msg}`);
  process.exit(2);
};

// ----- preconditions ----------------------------------------------------------

async function health() {
  const nodeHttp = env.node.replace(/^ws/, 'http');
  const rpc = await fetch(nodeHttp, {
    method: 'POST',
    headers: { 'content-type': 'application/json' },
    body: JSON.stringify({ id: 1, jsonrpc: '2.0', method: 'chain_getHeader', params: [] }),
  }).then((r) => r.json(), () => null);
  if (!rpc?.result) die(`no node at ${nodeHttp}: start the devnet (midnight/devnet/compose.yml)`);
  const idx = await fetch(env.indexer, {
    method: 'POST',
    headers: { 'content-type': 'application/json' },
    body: JSON.stringify({ query: '{ block { height } }' }),
  }).then((r) => r.json(), () => null);
  if (!idx?.data?.block) die(`no indexer at ${env.indexer}`);
  const ps = await fetch(`${env.proofServer}/health`).then((r) => r.ok, () => false);
  if (!ps) die(`no proof server at ${env.proofServer}/health`);
  say(`devnet up: node block ${parseInt(rpc.result.number, 16)}, indexer block ${idx.data.block.height}, proof server ok`);
}

function build() {
  if (process.env.SIDECAR_MAIN) {
    if (!existsSync(sidecarMain)) die(`no sidecar at ${sidecarMain}`);
    say(`sidecar: ${sidecarMain}`);
  } else buildSidecar();
  if (sidecarOnly) return null;
  return buildMetis();
}

function buildSidecar() {
  if (!existsSync(join(sidecarDir, 'node_modules'))) {
    say('sidecar: npm ci');
    if (spawnSync('npm', ['ci', '--no-fund', '--no-audit'], { cwd: sidecarDir, stdio: 'inherit' }).status !== 0) die('npm ci failed');
  }
  say('sidecar: npm run build');
  if (spawnSync('npm', ['run', 'build', '--silent'], { cwd: sidecarDir, stdio: ['ignore', 'ignore', 'inherit'] }).status !== 0) {
    die('sidecar build failed');
  }
}

function buildMetis() {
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

function walletSeed() {
  if (!existsSync(env.wallets)) die(`no wallets file at ${env.wallets}: run midnight/devnet/fund-wallets.sh, or set WALLETS`);
  const w = JSON.parse(readFileSync(env.wallets, 'utf8'))[env.wallet];
  if (!w?.seed) die(`wallet ${env.wallet} is not in ${env.wallets}`);
  return w;
}

// ----- the sidecar, as Metis runs it -------------------------------------------

class Sidecar {
  constructor() {
    this.child = spawn('node', [sidecarMain], { stdio: ['pipe', 'pipe', 'pipe'] });
    this.nextId = 1;
    this.waiting = new Map();
    this.stderr = [];
    createInterface({ input: this.child.stdout }).on('line', (line) => {
      const msg = JSON.parse(line); // stdout must carry protocol lines only
      this.waiting.get(msg.id)?.(msg);
      this.waiting.delete(msg.id);
    });
    createInterface({ input: this.child.stderr }).on('line', (line) => this.stderr.push(line));
    this.exited = new Promise((r) => this.child.on('exit', (code) => r(code)));
  }

  call(method, params = {}) {
    const id = this.nextId++;
    return new Promise((resolve) => {
      this.waiting.set(id, resolve);
      this.child.stdin.write(`${JSON.stringify({ jsonrpc: '2.0', id, method, params })}\n`);
    });
  }
}

async function sidecarLeg(seed, tmp) {
  const s = new Sidecar();
  const timings = {};
  let t = Date.now();
  const init = await s.call('init', {
    networkId: 'undeployed',
    nodeUrl: env.node,
    indexerUrl: env.indexer,
    proofServerUrl: env.proofServer,
    dataDir: join(tmp, 'sidecar-data'),
    seed,
  });
  check(!init.error && init.result.address.startsWith('mn_addr_undeployed1'), 'sidecar init', init.result?.address ?? JSON.stringify(init.error));
  let status;
  for (;;) {
    status = await s.call('status');
    if (status.error || status.result.synced) break;
    await new Promise((r) => setTimeout(r, 500));
  }
  timings.syncMs = Date.now() - t;
  check(status.result?.synced === true, 'wallet synced', `${timings.syncMs} ms; NIGHT ${status.result?.balances.night}, DUST ${status.result?.balances.dust}`);

  const early = await s.call('notarize', { commitment: '00'.repeat(32) });
  check(early.error?.data?.code === 'NO_CONTRACT', 'notarize before any contract is NO_CONTRACT');
  const bad = await s.call('notarize', { commitment: 'xyz' });
  check(bad.error?.data?.code === 'INVALID_PARAMS', 'malformed commitment is INVALID_PARAMS');

  say('deploying the notary contract');
  t = Date.now();
  const dep = await s.call('deploy');
  timings.deployMs = Date.now() - t;
  if (!check(!dep.error, 'deploy', dep.error ? JSON.stringify(dep.error) : `contract ${dep.result.contractAddress}, block ${dep.result.blockHeight}, ${timings.deployMs} ms`)) {
    throw new Error('deploy failed');
  }
  const contract = dep.result.contractAddress;

  const commitment = randomBytes(32).toString('hex');
  say(`notarizing ${commitment}`);
  t = Date.now();
  const n1 = await s.call('notarize', { commitment });
  timings.notarizeMs = Date.now() - t;
  check(
    !n1.error && /^[0-9a-f]{64}$/.test(n1.result.txHash) && n1.result.blockHeight > 0,
    'notarize',
    n1.error ? JSON.stringify(n1.error) : `tx ${n1.result.txHash}, block ${n1.result.blockHeight}, time ${new Date(n1.result.blockTimeMs).toISOString()}`,
  );
  timings.notarize = n1.result?.timingsMs;

  t = Date.now();
  const n2 = await s.call('notarize', { commitment });
  timings.repeatMs = Date.now() - t;
  check(n2.result?.alreadyNotarized === true, 'repeat notarize answers alreadyNotarized', `${timings.repeatMs} ms`);

  const shut = await s.call('shutdown');
  const code = await s.exited;
  check(shut.result?.ok === true && code === 0, 'shutdown', `exit ${code}`);
  const seedSeen = s.stderr.some((l) => l.includes(seed));
  check(!seedSeen, 'the seed never appears in the sidecar log');
  return { contract, commitment, tx: n1.result, deployFee: dep.result.feePaid, timings };
}

// ----- Metis -------------------------------------------------------------------

function metis(bin, dataDir, args) {
  const r = spawnSync(bin, args, { env: { ...process.env, METIS_DATA_DIR: dataDir }, encoding: 'utf8' });
  return { code: r.status, out: r.stdout, err: r.stderr };
}

function taskId(dataDir, content) {
  // node:sqlite is built into Node 22.
  return import('node:sqlite').then(({ DatabaseSync }) => {
    const db = new DatabaseSync(join(dataDir, 'metis.db'), { readOnly: true });
    const row = db.prepare('SELECT id FROM items WHERE content = ?').get(content);
    db.close();
    return row?.id;
  });
}

async function metisLeg(bin, seed, contract, tmp) {
  const dataDir = join(tmp, 'metis-data');
  const content = `Ship v1 (e2e ${new Date().toISOString()})`;
  const planify = join(tmp, 'planify.json');
  writeFileSync(
    planify,
    JSON.stringify({
      version: '2.0',
      date: new Date().toISOString(),
      labels: [],
      projects: [{ id: 'p1', name: 'Notarize e2e', color: 'blue', inbox_project: false, child_order: 1 }],
      sections: [],
      items: [{ id: 'i1', content, description: 'An end-to-end notarization.', project_id: 'p1', priority: 1, child_order: 1 }],
    }),
  );
  const imp = metis(bin, dataDir, ['import-planify', planify]);
  check(imp.code === 0, 'metis import-planify', imp.out.trim() || imp.err.trim());
  const id = await taskId(dataDir, content);
  if (!check(Number.isInteger(id), 'task in the throwaway store', `id ${id}`)) throw new Error('no task');

  const config = join(tmp, 'dev-config.json');
  writeFileSync(
    config,
    JSON.stringify({
      networkId: 'undeployed',
      nodeUrl: env.node,
      indexerUrl: env.indexer,
      proofServerUrl: env.proofServer,
      contractAddress: contract,
      dataDir: join(tmp, 'sidecar-data-metis'),
      seed,
    }),
    { mode: 0o600 },
  );
  const proof = join(tmp, 'task.metis-proof.json');
  say('metis notarize --dev-sidecar');
  const t = Date.now();
  const n = metis(bin, dataDir, ['notarize', '--task', String(id), '--dev-sidecar', sidecarMain, '--dev-config', config, '--out', proof]);
  const notarizeMs = Date.now() - t;
  console.log(n.out.trim().replace(/^/gm, '      '));
  check(n.code === 0 && existsSync(proof), 'metis notarize --dev-sidecar', `${notarizeMs} ms${n.code === 0 ? '' : `; ${n.err.trim().split('\n').filter((l) => !l.startsWith('[metis-sidecar]')).join(' / ')}`}`);
  check(!(n.out + n.err).includes(seed), 'the seed never appears in metis output');

  const p = JSON.parse(readFileSync(proof, 'utf8'));
  check(p.network === 'undeployed' && p.contract === contract && /^[0-9a-f]{64}$/.test(p.tx_hash), 'proof file carries network, contract and transaction');
  const row = await import('node:sqlite').then(({ DatabaseSync }) => {
    const db = new DatabaseSync(join(dataDir, 'metis.db'), { readOnly: true });
    const r = db.prepare('SELECT status, tx_hash, block_height, block_time_ms FROM notarizations WHERE item_id = ?').get(id);
    db.close();
    return r;
  });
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

  // Negative 2: a self-consistent proof whose commitment was never submitted
  // (fresh salt), pointing at the real transaction.
  const salt = randomBytes(32);
  const domain = Buffer.alloc(32);
  domain.write('metis:notary:v1', 'utf8');
  const digest = createHash('sha256').update(Buffer.from(p.snapshot, 'base64')).digest();
  const commitment = createHash('sha256').update(Buffer.concat([salt, domain, digest])).digest('hex');
  const absent = join(tmp, 'absent.metis-proof.json');
  writeFileSync(absent, JSON.stringify({ ...p, salt: salt.toString('hex'), commitment }));
  const va = metis(bin, dataDir, ['verify-proof', '--indexer', env.indexer, absent]);
  check(va.code === 1 && va.err.includes('the commitment is not in contract'), 'verify-proof: never-submitted commitment is not in the state', va.err.trim());

  // Negative 3: a transaction the indexer doesn't know.
  const unknown = join(tmp, 'unknown-tx.metis-proof.json');
  writeFileSync(unknown, JSON.stringify({ ...p, tx_hash: randomBytes(32).toString('hex') }));
  const vu = metis(bin, dataDir, ['verify-proof', '--indexer', env.indexer, unknown]);
  check(vu.code === 1 && vu.err.includes('no transaction'), 'verify-proof: unknown transaction is not found', vu.err.trim());

  return { notarizeMs, proof: p };
}

// ----- main --------------------------------------------------------------------

const tmp = mkdtempSync(join(tmpdir(), 'metis-e2e-'));
try {
  await health();
  const built = build();
  // The cargo target dir may be shared with other checkouts: use a private copy.
  const bin = join(tmp, 'metis');
  if (built) {
    copyFileSync(built, bin);
    chmodSync(bin, 0o755);
  }
  const { seed, address } = walletSeed();
  say(`wallet ${env.wallet}: ${address}`);

  const a = await sidecarLeg(seed, tmp);
  const b = sidecarOnly ? null : await metisLeg(bin, seed, a.contract, tmp);

  console.log('\nSummary');
  console.log(`  contract        ${a.contract}`);
  console.log(`  sidecar tx      ${a.tx?.txHash} (block ${a.tx?.blockHeight})`);
  if (b) console.log(`  metis tx        ${b.proof.tx_hash} (block ${b.proof.block_height}, ${new Date(b.proof.block_time_ms).toISOString()})`);
  console.log(`  wallet sync     ${a.timings.syncMs} ms`);
  console.log(`  deploy          ${a.timings.deployMs} ms`);
  console.log(`  notarize        ${a.timings.notarizeMs} ms: ${JSON.stringify(a.timings.notarize)}`);
  console.log(`  repeat check    ${a.timings.repeatMs} ms`);
  if (b) console.log(`  metis notarize  ${b.notarizeMs} ms (process start, sync, prove, submit, inclusion)`);
  console.log(`  fees paid       deploy ${a.deployFee}, notarize ${a.tx?.feePaid} (SPECK, from the indexer)`);
  console.log(failures === 0 ? '\nALL PASSED' : `\n${failures} FAILED`);
} finally {
  if (process.env.KEEP_TMP) console.log(`kept ${tmp}`);
  else rmSync(tmp, { recursive: true, force: true });
}
process.exit(failures === 0 ? 0 : 1);
