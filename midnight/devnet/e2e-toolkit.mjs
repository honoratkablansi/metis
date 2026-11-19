#!/usr/bin/env node
// End-to-end test of Notarize option E (docs/NOTARIZE.md): midnight-node-toolkit
// as a child process instead of the Node sidecar, against the local devnet.
//
//   TOOLKIT=/path/to/midnight-node-toolkit TOOLKIT_JS_PATH=/path/to/toolkit-js \
//   WALLETS=/path/to/wallets.json node midnight/devnet/e2e-toolkit.mjs
//
// 1. The toolkit, driven from here: deploy a notary contract (generate-intent
//    deploy, send-intent to a file, contract-address, send).
// 2. Metis: a throwaway METIS_DATA_DIR with one imported task,
//    `metis notarize --toolkit` (N0's prepare, four toolkit runs, the block
//    from the indexer, the stored row), then `metis verify-proof` against the
//    devnet indexer: valid. A tampered proof, a never-submitted commitment and
//    an unknown transaction must fail.
// 3. The same commitment again, through the toolkit: the circuit must refuse
//    it locally ("already notarized").
//
// Environment:
//   TOOLKIT           the toolkit executable (required); midnight/devnet/toolkit-docker.sh runs the image
//   TOOLKIT_JS_PATH   a built toolkit-js (required for a native toolkit; the image has its own)
//   PROVE             server (default: through PROOF_SERVER_URL) or local (in-process)
//   COMPACTC_VERSION  toolkit-js variant (default 0.36.0)
//   WALLETS, WALLET   wallets file and name (default midnight/devnet/wallets.json, E)
//   METIS_BIN         a built metis binary; default: `cargo build`, then the binary it reports
//   NODE_URL          default ws://127.0.0.1:19944
//   INDEXER_URL       default http://127.0.0.1:18088/api/v4/graphql
//   PROOF_SERVER_URL  default http://127.0.0.1:16300
//   KEEP_TMP=1        keep the temporary directory

import { spawnSync } from 'node:child_process';
import { createHash, randomBytes } from 'node:crypto';
import { copyFileSync, chmodSync, existsSync, mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { dirname, join, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';

const here = dirname(fileURLToPath(import.meta.url));
const repo = resolve(here, '..', '..');
const contractDir = join(repo, 'midnight', 'contract', 'managed', 'notary');
const env = {
  toolkit: process.env.TOOLKIT,
  toolkitJs: process.env.TOOLKIT_JS_PATH ?? '/toolkit-js',
  compactc: process.env.COMPACTC_VERSION ?? '0.36.0',
  prove: process.env.PROVE ?? 'server',
  wallets: process.env.WALLETS ?? join(here, 'wallets.json'),
  wallet: process.env.WALLET ?? 'E',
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
  console.error(`e2e-toolkit: ${msg}`);
  process.exit(2);
};

// ----- preconditions ----------------------------------------------------------

async function gql(query) {
  return fetch(env.indexer, {
    method: 'POST',
    headers: { 'content-type': 'application/json' },
    body: JSON.stringify({ query }),
  }).then((r) => r.json(), () => null);
}

async function health() {
  if (!env.toolkit) die('set TOOLKIT to the midnight-node-toolkit executable (or midnight/devnet/toolkit-docker.sh)');
  if (!['server', 'local'].includes(env.prove)) die('PROVE must be server or local');
  const nodeHttp = env.node.replace(/^ws/, 'http');
  const rpc = await fetch(nodeHttp, {
    method: 'POST',
    headers: { 'content-type': 'application/json' },
    body: JSON.stringify({ id: 1, jsonrpc: '2.0', method: 'chain_getHeader', params: [] }),
  }).then((r) => r.json(), () => null);
  if (!rpc?.result) die(`no node at ${nodeHttp}: start the devnet (midnight/devnet/compose.yml)`);
  const idx = await gql('{ block { height } }');
  if (!idx?.data?.block) die(`no indexer at ${env.indexer}`);
  if (env.prove === 'server') {
    const ps = await fetch(`${env.proofServer}/health`).then((r) => r.ok, () => false);
    if (!ps) die(`no proof server at ${env.proofServer}/health`);
  }
  const version = spawnSync(env.toolkit, ['version'], { encoding: 'utf8' });
  if (version.status !== 0) die(`${env.toolkit} version failed: ${version.stderr}`);
  say(`devnet up: node block ${parseInt(rpc.result.number, 16)}, indexer block ${idx.data.block.height}`);
  say(`toolkit: ${version.stdout.trim().split('\n').join(', ')}; proving ${env.prove === 'server' ? `through ${env.proofServer}` : 'in-process'}`);
}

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

function walletSeed() {
  if (!existsSync(env.wallets)) die(`no wallets file at ${env.wallets}: run midnight/devnet/fund-wallets.sh, or set WALLETS`);
  const w = JSON.parse(readFileSync(env.wallets, 'utf8'))[env.wallet];
  if (!w?.seed) die(`wallet ${env.wallet} is not in ${env.wallets}`);
  return w;
}

// ----- the toolkit, driven from here -------------------------------------------

/** Everything any process printed, to check the seed never shows up. */
const transcript = [];

function toolkit(cacheDir, args) {
  mkdirSync(cacheDir, { recursive: true, mode: 0o700 });
  const r = spawnSync(env.toolkit, args, {
    cwd: cacheDir,
    encoding: 'utf8',
    maxBuffer: 256 * 1024 * 1024,
    env: {
      ...process.env,
      TOOLKIT_JS_PATH: env.toolkitJs,
      COMPACTC_VERSION: env.compactc,
      MN_FETCH_CACHE: `redb:${join(cacheDir, 'fetch.db')}`,
      MN_LEDGER_CACHE_DB: join(cacheDir, 'ledger'),
      NO_COLOR: '1',
      TOOLKIT_DOCKER_MOUNTS: `${contractDir} ${dirname(cacheDir)}`,
    },
  });
  const out = (r.stdout ?? '') + (r.stderr ?? '');
  transcript.push(out);
  return { code: r.status, out };
}

/** The finalized transaction in `send-intent`/`generate-txs --log-json` output. */
function sentTx(out) {
  let hash;
  let finalized = false;
  for (const line of out.split('\n')) {
    let entry;
    try {
      entry = JSON.parse(line);
    } catch {
      continue;
    }
    if (entry.fields?.message === 'SENDING') hash = entry.fields.midnight_tx_hash?.replace(/^0x/, '');
    if (entry.fields?.message === 'FINALIZED') finalized = true;
  }
  return finalized ? hash : undefined;
}

function contractConfig(dir) {
  const path = join(dir, 'deploy.config.ts');
  writeFileSync(
    path,
    `import { CompiledContract, ContractExecutable } from '@midnight-ntwrk/compact-js/effect';
import { Contract } from ${JSON.stringify(join(contractDir, 'contract', 'index.js'))};
export default {
  contractExecutable: CompiledContract.make('metis-notary', Contract).pipe(
    CompiledContract.withVacantWitnesses,
    CompiledContract.withCompiledFileAssets(${JSON.stringify(contractDir)}),
    ContractExecutable.make,
  ),
  createInitialPrivateState: () => ({}),
};
`,
  );
  return path;
}

const proving = () => (env.prove === 'server' ? ['--proof-server', env.proofServer] : []);

async function deployLeg(seed, cacheDir) {
  const timings = {};
  let t = Date.now();
  const cp = toolkit(cacheDir, ['show-address', '--network', 'undeployed', '--seed', seed, '--coin-public']);
  const coinPublic = cp.out.trim().split('\n').pop().trim();
  check(cp.code === 0 && /^[0-9a-f]{64}$/.test(coinPublic), 'toolkit show-address --coin-public', coinPublic);

  const work = join(cacheDir, 'deploy');
  mkdirSync(work, { recursive: true });
  const config = contractConfig(work);
  t = Date.now();
  const gi = toolkit(cacheDir, [
    'generate-intent', 'deploy', '--config', config, '--network', 'undeployed', '--coin-public', coinPublic,
    '--output-intent', join(work, 'deploy.bin'), '--output-private-state', join(work, 'ps.json'),
    '--output-zswap-state', join(work, 'zswap.json'),
  ]);
  timings.deployIntentMs = Date.now() - t;
  if (!check(gi.code === 0, 'toolkit generate-intent deploy', `${timings.deployIntentMs} ms (first run compiles the TypeScript config)`)) {
    console.log(gi.out);
    throw new Error('deploy intent failed');
  }

  // send-intent to a file first: contract-address reads the address from the
  // transaction, and the toolkit doesn't print it.
  t = Date.now();
  const si = toolkit(cacheDir, [
    'send-intent', '--src-url', env.node, '--intent-file', join(work, 'deploy.bin'),
    '--compiled-contract-dir', contractDir, '--funding-seed', seed, '--dest-file', join(work, 'deploy_tx.mn'), ...proving(),
  ]);
  timings.deployBuildMs = Date.now() - t;
  if (!check(si.code === 0 && existsSync(join(work, 'deploy_tx.mn')), 'toolkit send-intent (deploy, to a file)', `${timings.deployBuildMs} ms, wallet sync from scratch included`)) {
    console.log(si.out.split('\n').slice(-20).join('\n'));
    throw new Error('deploy tx failed');
  }
  const ca = toolkit(cacheDir, ['contract-address', '--src-file', join(work, 'deploy_tx.mn')]);
  const contract = ca.out.trim().split('\n').pop().trim();
  check(ca.code === 0 && /^[0-9a-f]{64}$/.test(contract), 'toolkit contract-address', contract);

  t = Date.now();
  const send = toolkit(cacheDir, ['--log-json', 'generate-txs', '--src-file', join(work, 'deploy_tx.mn'), '--dest-url', env.node, 'send']);
  timings.deploySendMs = Date.now() - t;
  const deployTx = sentTx(send.out);
  check(send.code === 0 && deployTx, 'toolkit generate-txs send (deploy)', `tx ${deployTx}, ${timings.deploySendMs} ms`);

  let action;
  for (let i = 0; i < 30 && !action; i++) {
    const r = await gql(`{ contractAction(address: "${contract}") { __typename transaction { hash block { height } } } }`);
    action = r?.data?.contractAction;
    if (!action) await new Promise((r) => setTimeout(r, 1000));
  }
  check(action?.__typename === 'ContractDeploy' && action.transaction.hash === deployTx, 'indexer sees the deploy', `block ${action?.transaction.block.height}`);
  return { contract, coinPublic, deployTx, timings };
}

/** The same commitment again: toolkit-js runs the circuit and must refuse it. */
function repeatLeg(cacheDir, contract, coinPublic, commitment) {
  const work = join(cacheDir, 'repeat');
  mkdirSync(work, { recursive: true });
  const config = contractConfig(work);
  writeFileSync(join(work, 'ps.json'), '{}');
  const t = Date.now();
  const st = toolkit(cacheDir, ['contract-state', '--src-url', env.node, '--contract-address', contract, '--dest-file', join(work, 'state.mn')]);
  check(st.code === 0, 'toolkit contract-state');
  const gi = toolkit(cacheDir, [
    'generate-intent', 'circuit', '--config', config, '--src-url', env.node, '--network', 'undeployed',
    '--coin-public', coinPublic, '--contract-address', contract, '--input-onchain-state', join(work, 'state.mn'),
    '--input-private-state', join(work, 'ps.json'), '--output-intent', join(work, 'intent.bin'),
    '--output-private-state', join(work, 'ps-out.json'), '--output-zswap-state', join(work, 'zswap.json'),
    'notarize', commitment,
  ]);
  const ms = Date.now() - t;
  check(gi.code !== 0 && gi.out.includes('failed assert: already notarized') && !existsSync(join(work, 'intent.bin')),
    'repeat: the circuit refuses a recorded commitment locally (nothing proved or sent)', `${ms} ms`);
  return ms;
}

// ----- Metis -------------------------------------------------------------------

function metis(bin, dataDir, args) {
  const r = spawnSync(bin, args, {
    env: { ...process.env, METIS_DATA_DIR: dataDir, TOOLKIT_DOCKER_MOUNTS: `${contractDir} ${dirname(dataDir)}` },
    encoding: 'utf8',
    maxBuffer: 64 * 1024 * 1024,
  });
  transcript.push(r.stdout + r.stderr);
  return { code: r.status, out: r.stdout, err: r.stderr };
}

async function metisLeg(bin, seed, contract, tmp, cacheDir) {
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
  const { DatabaseSync } = await import('node:sqlite');
  const db = new DatabaseSync(join(dataDir, 'metis.db'), { readOnly: true });
  const id = db.prepare('SELECT id FROM items WHERE content = ?').get(content)?.id;
  db.close();
  if (!check(Number.isInteger(id), 'task in the throwaway store', `id ${id}`)) throw new Error('no task');

  const config = join(tmp, 'dev-config.json');
  writeFileSync(
    config,
    JSON.stringify({
      networkId: 'undeployed',
      nodeUrl: env.node,
      indexerUrl: env.indexer,
      ...(env.prove === 'server' ? { proofServerUrl: env.proofServer } : {}),
      contractAddress: contract,
      seed,
      toolkitJsPath: env.toolkitJs,
      compactcVersion: env.compactc,
      contractDir,
      cacheDir,
    }),
    { mode: 0o600 },
  );
  const proof = join(tmp, 'task.metis-proof.json');
  say('metis notarize --toolkit');
  const t = Date.now();
  const n = metis(bin, dataDir, ['notarize', '--task', String(id), '--toolkit', env.toolkit, '--dev-config', config, '--out', proof]);
  const notarizeMs = Date.now() - t;
  console.log(n.out.trim().replace(/^/gm, '      '));
  check(n.code === 0 && existsSync(proof), 'metis notarize --toolkit', `${notarizeMs} ms${n.code === 0 ? '' : `; ${n.err.trim()}`}`);

  const p = JSON.parse(readFileSync(proof, 'utf8'));
  check(p.network === 'undeployed' && p.contract === contract && /^[0-9a-f]{64}$/.test(p.tx_hash), 'proof file carries network, contract and transaction');
  const db2 = new DatabaseSync(join(dataDir, 'metis.db'), { readOnly: true });
  const row = db2.prepare('SELECT status, tx_hash, block_height, block_time_ms FROM notarizations WHERE item_id = ?').get(id);
  db2.close();
  check(row?.status === 'confirmed' && row.tx_hash === p.tx_hash && row.block_height > 0, 'notarizations row is confirmed with the transaction and block', JSON.stringify(row));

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

  const fee = await gql(`{ transactions(offset: {hash: "${p.tx_hash}"}) { ... on RegularTransaction { fees { paidFees } } } }`);
  return { notarizeMs, proof: p, fee: fee?.data?.transactions?.[0]?.fees?.paidFees, steps: n.out.match(/toolkit steps: (.*)/)?.[1] };
}

// ----- main --------------------------------------------------------------------

const tmp = mkdtempSync(join(tmpdir(), 'metis-e2e-toolkit-'));
try {
  await health();
  const built = build();
  // The cargo target dir may be shared with other checkouts: use a private copy.
  const bin = join(tmp, 'metis');
  copyFileSync(built, bin);
  chmodSync(bin, 0o755);
  const { seed, address } = walletSeed();
  say(`wallet ${env.wallet}: ${address}`);
  const cacheDir = join(tmp, 'toolkit-cache');

  say('deploying the notary contract with the toolkit');
  const d = await deployLeg(seed, cacheDir);
  const m = await metisLeg(bin, seed, d.contract, tmp, cacheDir);
  say('the same commitment again, through the toolkit');
  const repeatMs = repeatLeg(cacheDir, d.contract, d.coinPublic, m.proof.commitment);
  check(!transcript.some((t) => t.includes(seed)), 'the seed never appears in toolkit or metis output');

  console.log('\nSummary');
  console.log(`  contract        ${d.contract} (deploy tx ${d.deployTx})`);
  console.log(`  metis tx        ${m.proof.tx_hash} (block ${m.proof.block_height}, ${new Date(m.proof.block_time_ms).toISOString()})`);
  console.log(`  proving         ${env.prove === 'server' ? `proof server ${env.proofServer}` : 'in-process'}`);
  console.log(`  deploy          intent ${d.timings.deployIntentMs} ms, build (sync from scratch, prove) ${d.timings.deployBuildMs} ms, send to finality ${d.timings.deploySendMs} ms`);
  console.log(`  metis notarize  ${m.notarizeMs} ms (process start to recorded row); ${m.steps}`);
  console.log(`  repeat check    ${repeatMs} ms (contract state + local circuit run)`);
  console.log(`  notarize fee    ${m.fee} SPECK (from the indexer)`);
  console.log(failures === 0 ? '\nALL PASSED' : `\n${failures} FAILED`);
} finally {
  if (process.env.KEEP_TMP) console.log(`kept ${tmp}`);
  else rmSync(tmp, { recursive: true, force: true });
}
process.exit(failures === 0 ? 0 : 1);
