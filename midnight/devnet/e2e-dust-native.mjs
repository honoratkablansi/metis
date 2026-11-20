#!/usr/bin/env node
// End-to-end test of phase B2 (docs/NOTARIZE.md §9 "What B2 does") against
// the local devnet: a brand-new wallet goes from test funds to a verified
// notarization with Metis alone, no Node sidecar and no proof server.
//
//   WALLETS=/path/to/wallets.json WALLET=B node midnight/devnet/e2e-dust-native.mjs
//
// 1. Make a fresh wallet from a random seed. Check `--wallet` shows no NIGHT
//    and that registering it is refused ("no tNIGHT").
// 2. Fund it from the funder wallet (WALLET, default B) with Metis's own NIGHT
//    transfer: `metis notarize --native --dev-config <B> --transfer 2000 --to <fresh>`.
// 3. `--wallet` shows the fresh wallet's 2,000 tNIGHT, one output not
//    registered for DUST.
// 4. Register for DUST through the app path (`metis notarize --register-dust`
//    with settings.json and METIS_DEV_SEED_FILE: the same code as the
//    Midnight page's button). A first registration pays its fee from the DUST
//    its NIGHT generated so far, so it may answer "Not yet … Try again in
//    about N minutes": the script waits and tries again.
// 5. Registering twice is refused clearly, on both the app path and the
//    development path (`--native --register-dust`), and nothing is sent.
// 6. Wait until DUST covers a notarization, then notarize a task through the
//    app path (`metis notarize --task`) and check `metis verify-proof`.
// 7. Send the NIGHT back to the funder with the fresh wallet's own DUST
//    (a transfer from a natively registered wallet; it also keeps the
//    funder's balance for the next run).
// 8. Neither seed appears in any output.
//
// The proof server URL points at a closed port and the Node path at a file
// that doesn't exist, so neither can be used. Every Metis run gets an
// unreachable D-Bus address, so the real keyring is never touched.
//
// Environment (all optional): WALLETS, WALLET (the funder, default B),
// METIS_BIN (a default-features build; default: `cargo build`), CONTRACT
// (default: the funder deploys a fresh notary in Rust, `--native --deploy`),
// AMOUNT (tNIGHT sent, default 2000), NODE_URL, INDEXER_URL, KEEP_TMP=1.

import { spawnSync } from 'node:child_process';
import { randomBytes } from 'node:crypto';
import { chmodSync, copyFileSync, existsSync, mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from 'node:fs';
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
  contract: process.env.CONTRACT?.replace(/^0x/, '').toLowerCase(),
  amount: process.env.AMOUNT ?? '2000',
};
const CLOSED_PROOF_SERVER = 'http://127.0.0.1:9';
const MISSING_NODE = '/nonexistent/metis-e2e/node';
/** DUST (SPECK) to wait for before notarizing: a notarization's fee is about 2.2e14. */
const DUST_FOR_NOTARIZE = 5n * 10n ** 14n;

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
  console.error(`e2e-dust-native: ${msg}`);
  process.exit(2);
};
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
/** Every Metis output, to check no seed shows. */
const outputs = [];
const timings = {};
const lastLines = (s, n = 3) => s.trim().split('\n').slice(-n).join(' / ');
const indent = (s) => s.trim().replace(/^/gm, '      ');

// ----- setup -----------------------------------------------------------------

async function gql(query, variables = {}) {
  return fetch(env.indexer, {
    method: 'POST',
    headers: { 'content-type': 'application/json' },
    body: JSON.stringify({ query, variables }),
  }).then((r) => r.json(), () => null);
}

async function health() {
  const idx = await gql('{ block { height } }');
  if (!idx?.data?.block) die(`no indexer at ${env.indexer}`);
  say(`devnet up: indexer block ${idx.data.block.height}`);
}

async function contractExists(address) {
  const c = await gql('query($a: HexEncoded!) { contractAction(address: $a) { __typename } }', { a: address });
  return Boolean(c?.data?.contractAction);
}

/** The funder deploys a notary in Rust (B4). */
function deploy(bin, tmp, seed) {
  const h = home(tmp, 'deployer', seed);
  const t = Date.now();
  const r = metis(bin, h, ['notarize', '--native', '--dev-config', h.devConfig, '--deploy']);
  console.log(indent(r.out));
  const address = r.out.match(/✔ deployed notary contract ([0-9a-f]{64})/)?.[1];
  timings.deploy = Date.now() - t;
  check(r.code === 0 && Boolean(address), 'notary contract deployed in Rust by the funder', `${timings.deploy} ms${r.code === 0 ? '' : `; ${lastLines(r.err)}`}`);
  if (!address) die('deploy failed');
  return address;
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

function funder() {
  if (!existsSync(env.wallets)) die(`no wallets file at ${env.wallets}: set WALLETS`);
  const w = JSON.parse(readFileSync(env.wallets, 'utf8'))[env.wallet];
  if (!w?.seed) die(`wallet ${env.wallet} is not in ${env.wallets}`);
  return w;
}

/** A throwaway Metis home with a 0600 seed file and a 0600 dev config. */
function home(tmp, name, seed) {
  const dir = join(tmp, name);
  const config = join(dir, 'config');
  const data = join(dir, 'data');
  mkdirSync(config, { recursive: true });
  mkdirSync(data, { recursive: true });
  const seedFile = join(dir, 'seed');
  writeFileSync(seedFile, seed, { mode: 0o600 });
  chmodSync(seedFile, 0o600);
  const devConfig = join(dir, 'dev-config.json');
  writeFileSync(
    devConfig,
    JSON.stringify({ networkId: 'undeployed', nodeUrl: env.node, indexerUrl: env.indexer, ...(env.contract ? { contractAddress: env.contract } : {}), seed }),
    { mode: 0o600 },
  );
  chmodSync(devConfig, 0o600);
  writeFileSync(
    join(config, 'settings.json'),
    JSON.stringify(
      {
        backup_automatic: false,
        notarize: {
          enabled: true,
          network: 'undeployed',
          networks: {
            undeployed: { contract_address: env.contract, node_url: env.node, indexer_url: env.indexer, proof_server_url: CLOSED_PROOF_SERVER },
          },
          node_path: MISSING_NODE,
        },
      },
      null,
      2,
    ),
  );
  return { config, data, seedFile, devConfig };
}

function metis(bin, h, args) {
  const e = {
    ...process.env,
    METIS_CONFIG_DIR: h.config,
    METIS_DATA_DIR: h.data,
    DBUS_SESSION_BUS_ADDRESS: 'unix:path=/nonexistent/metis-e2e-bus',
    RUST_LOG: 'warn',
    METIS_NODE: MISSING_NODE,
    METIS_DEV_SEED_FILE: h.seedFile,
  };
  delete e.METIS_SIDECAR;
  delete e.METIS_NOTARIZE_BACKEND;
  const r = spawnSync(bin, args, { env: e, encoding: 'utf8', cwd: h.data, timeout: 15 * 60 * 1000 });
  const res = { code: r.status, out: r.stdout ?? '', err: r.stderr ?? '' };
  outputs.push(res.out, res.err);
  return res;
}

/** `--native --wallet`: address, NIGHT (STAR, outputs, unregistered), DUST (SPECK). */
function walletView(bin, h) {
  const r = metis(bin, h, ['notarize', '--native', '--dev-config', h.devConfig, '--wallet']);
  const night = r.out.match(/^NIGHT\s+(\d+) STAR .* in (\d+) outputs, (\d+) not registered/m);
  const dust = r.out.match(/^DUST\s+(\d+) SPECK/m);
  return {
    r,
    address: r.out.match(/^wallet\s+(\S+)/m)?.[1],
    night: night ? BigInt(night[1]) : null,
    outputs: night ? Number(night[2]) : null,
    unregistered: night ? Number(night[3]) : null,
    dust: dust ? BigInt(dust[1]) : null,
  };
}

async function addTask(bin, h, tmp, content) {
  const planify = join(tmp, `planify-${Date.now()}.json`);
  writeFileSync(
    planify,
    JSON.stringify({
      version: '2.0',
      date: new Date().toISOString(),
      labels: [],
      projects: [{ id: 'p1', name: 'Notarize DUST native e2e', color: 'blue', inbox_project: false, child_order: 1 }],
      sections: [],
      items: [{ id: `i${Date.now()}`, content, description: 'A fresh wallet, funded, registered and notarizing natively.', project_id: 'p1', priority: 1, child_order: 1 }],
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

// ----- main --------------------------------------------------------------------

const tmp = mkdtempSync(join(tmpdir(), 'metis-e2e-dust-native-'));
const fresh = randomBytes(32).toString('hex');
try {
  await health();
  const built = build();
  const bin = join(tmp, 'metis');
  copyFileSync(built, bin);
  chmodSync(bin, 0o755);
  const b = funder();
  if (env.contract) {
    if (!(await contractExists(env.contract))) die(`no contract ${env.contract} on this devnet`);
  } else {
    say('the funder deploys a notary contract in Rust');
    env.contract = deploy(bin, tmp, b.seed);
  }
  const bh = home(tmp, 'funder', b.seed);
  const fh = home(tmp, 'fresh', fresh);
  say(`funder ${env.wallet}: ${b.address}; contract ${env.contract}`);

  // 1. A fresh wallet: no NIGHT, nothing to register.
  let w = walletView(bin, fh);
  const address = w.address;
  check(w.r.code === 0 && address?.startsWith('mn_addr_undeployed1'), 'fresh wallet: --wallet answers', address ?? lastLines(w.r.err));
  check(w.night === 0n && w.outputs === 0 && w.dust === 0n, 'fresh wallet: no NIGHT, no DUST', `NIGHT ${w.night}, DUST ${w.dust}`);
  let r = metis(bin, fh, ['notarize', '--register-dust']);
  check(r.code === 1 && r.err.includes('no tNIGHT to register'), 'no NIGHT: registering is refused clearly', lastLines(r.err, 1));

  // 2. Fund it with Metis's own NIGHT transfer.
  const bBefore = walletView(bin, bh);
  check(bBefore.address === b.address, 'funder: --wallet shows the funder address');
  say(`metis notarize --native --transfer ${env.amount} (funder → fresh)`);
  let t = Date.now();
  r = metis(bin, bh, ['notarize', '--native', '--dev-config', bh.devConfig, '--transfer', env.amount, '--to', address]);
  timings.transfer = Date.now() - t;
  console.log(indent(r.out));
  check(r.code === 0 && r.out.includes('✔ sent'), 'NIGHT transfer from the funder, in Rust', `${timings.transfer} ms${r.code === 0 ? '' : `; ${lastLines(r.err)}`}`);
  const star = BigInt(Math.round(Number(env.amount) * 1e6));

  // 3. The NIGHT shows.
  w = walletView(bin, fh);
  console.log(indent(w.r.out));
  check(w.night === star && w.outputs === 1 && w.unregistered === 1, 'fresh wallet: the NIGHT balance shows, not registered yet', `${w.night} STAR, ${w.unregistered} unregistered`);
  const bAfter = walletView(bin, bh);
  check(bAfter.night === bBefore.night - star, 'funder: its NIGHT went down by the amount', `${bBefore.night} → ${bAfter.night}`);

  // 4. Register for DUST through the app path; wait while the NIGHT
  //    generates its own fee.
  say('metis notarize --register-dust (app path), retried while "Not yet"');
  t = Date.now();
  let notYet = 0;
  let waitSaid = null;
  for (;;) {
    r = metis(bin, fh, ['notarize', '--register-dust']);
    if (r.code === 0 || !r.err.includes('Not yet')) break;
    notYet++;
    waitSaid ??= r.err.match(/Try again in about [^.]+\./)?.[0];
    if (Date.now() - t > 10 * 60 * 1000) break;
    await sleep(10_000);
  }
  timings.register = Date.now() - t;
  console.log(indent(r.out + r.err));
  if (notYet > 0) console.log(`      ("Not yet" ${notYet} time(s) first; it said: ${waitSaid})`);
  check(r.code === 0 && r.out.includes('✔ registered 1 NIGHT output(s)'), 'registered for DUST through the app path', `${timings.register} ms, ${notYet} "not yet" answer(s)${r.code === 0 ? '' : `; ${lastLines(r.err)}`}`);
  check(notYet === 0 || /Try again in about \d+ minutes?\./.test(waitSaid ?? ''), 'a too-early registration says how long to wait', waitSaid ?? 'not needed this run');
  check(r.out.includes('(native backend)') && r.out.includes('tNIGHT'), 'the app path shows the NIGHT balance', lastLines(r.out.split('\n')[0] ?? '', 1));

  // 5. Twice: refused, nothing sent.
  r = metis(bin, fh, ['notarize', '--register-dust']);
  check(r.code === 1 && r.err.includes('Nothing to register') && !r.out.includes('registered 1'), 'registering twice (app path): refused, nothing sent', lastLines(r.err, 1));
  r = metis(bin, fh, ['notarize', '--native', '--dev-config', fh.devConfig, '--register-dust']);
  check(r.code === 1 && r.err.includes('Already registered') && !r.out.includes('submitted'), 'registering twice (--native): refused, nothing sent', lastLines(r.err, 1));
  w = walletView(bin, fh);
  check(w.unregistered === 0 && w.night === star, 'fresh wallet: its NIGHT now generates DUST', `${w.unregistered} unregistered, DUST ${w.dust}`);

  // 6. Wait for DUST, then notarize through the app path.
  say(`waiting for ${DUST_FOR_NOTARIZE} SPECK of DUST`);
  t = Date.now();
  while (w.dust !== null && w.dust < DUST_FOR_NOTARIZE && Date.now() - t < 10 * 60 * 1000) {
    await sleep(5_000);
    w = walletView(bin, fh);
  }
  timings.dust = Date.now() - t;
  check(w.dust >= DUST_FOR_NOTARIZE, 'DUST accrued', `${w.dust} SPECK after ${timings.dust} ms`);

  const id = await addTask(bin, fh, tmp, `Fresh wallet (DUST native e2e ${new Date().toISOString()})`);
  const proof = join(tmp, 'dust-native.metis-proof.json');
  say('metis notarize --task (app path) from the fresh wallet');
  t = Date.now();
  r = metis(bin, fh, ['notarize', '--task', String(id), '--out', proof]);
  timings.notarize = Date.now() - t;
  console.log(indent(r.out));
  check(r.code === 0 && existsSync(proof), 'notarized from the fresh wallet through the app path', `${timings.notarize} ms${r.code === 0 ? '' : `; ${lastLines(r.err)}`}`);
  check(r.out.includes(`wallet ${address}`) && r.out.includes('(native backend)'), 'it was the fresh wallet, on the native backend');
  let p = null;
  if (existsSync(proof)) {
    p = JSON.parse(readFileSync(proof, 'utf8'));
    const row = (await rows(fh)).find((x) => x.item_id === id);
    check(row?.status === 'confirmed' && row.tx_hash === p.tx_hash, 'row is confirmed with the transaction', JSON.stringify(row));
    const v = metis(bin, fh, ['verify-proof', '--indexer', env.indexer, proof]);
    console.log(indent(v.out));
    check(v.code === 0 && v.out.includes('✔ Valid.'), 'verify-proof: valid', `exit ${v.code}`);
  }

  // 7. Send the NIGHT back to the funder, paid with the fresh wallet's DUST.
  say(`waiting for DUST again, then sending the ${env.amount} tNIGHT back to the funder`);
  t = Date.now();
  w = walletView(bin, fh);
  while (w.dust !== null && w.dust < DUST_FOR_NOTARIZE && Date.now() - t < 10 * 60 * 1000) {
    await sleep(5_000);
    w = walletView(bin, fh);
  }
  const bBack = walletView(bin, bh);
  r = metis(bin, fh, ['notarize', '--native', '--dev-config', fh.devConfig, '--transfer', env.amount, '--to', b.address]);
  timings.back = Date.now() - t;
  check(r.code === 0 && r.out.includes('✔ sent'), 'NIGHT sent back to the funder from the fresh wallet', `${timings.back} ms (with waiting)${r.code === 0 ? '' : `; ${lastLines(r.err)}`}`);
  const bEnd = walletView(bin, bh);
  w = walletView(bin, fh);
  check(bEnd.night === bBack.night + star && w.night === 0n, 'the funder got it back; the fresh wallet holds no NIGHT', `${bBack.night} → ${bEnd.night}`);

  // 8. No seed anywhere.
  check(!outputs.some((o) => o.includes(fresh)), 'the fresh seed appears in no output', `${outputs.length / 2} runs`);
  check(!outputs.some((o) => o.includes(b.seed)), "the funder's seed appears in no output");

  console.log('\nSummary');
  console.log(`  fresh wallet  ${address}`);
  console.log(`  contract      ${env.contract}`);
  if (p) console.log(`  notarized     ${p.tx_hash} (block ${p.block_height})`);
  console.log(
    `  timings       transfer ${timings.transfer} ms, register ${timings.register} ms (with waiting), ` +
      `DUST wait ${timings.dust} ms, notarize ${timings.notarize} ms, send back ${timings.back} ms (with waiting)`,
  );
  console.log(`  total         ${((Date.now() - t0) / 1000).toFixed(1)} s`);
  console.log(failures === 0 ? '\nALL PASSED' : `\n${failures} FAILED`);
} finally {
  if (process.env.KEEP_TMP) console.log(`kept ${tmp} (it holds seeds: delete it)`);
  else rmSync(tmp, { recursive: true, force: true });
}
process.exit(failures === 0 ? 0 : 1);
