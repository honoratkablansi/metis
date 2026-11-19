#!/usr/bin/env node
// End-to-end test of Notarize option D (docs/NOTARIZE.md, "Option D") on the
// local devnet: Metis serves the notarize page, headless Chromium opens it,
// a test wallet (testkit-js's DAppConnectorWalletAdapter, seed-backed) is
// offered as window.midnight[…], proves, balances and submits; Metis records
// the transaction and confirms it with the indexer; `metis verify-proof`
// says ✔ Valid. Then the failure paths.
//
//   PLAYWRIGHT_BROWSERS_PATH=$(nix-build '<nixpkgs>' -A playwright-driver.browsers --no-out-link) \
//   WALLETS=/path/to/wallets.json WALLET=D node e2e/e2e.mjs
//
// Environment (all optional except a browser):
//   PLAYWRIGHT_BROWSERS_PATH  browsers for playwright-core 1.56.1 (chromium revision 1194)
//   CHROMIUM                  or: a chromium executable to use instead
//   WALLETS / WALLET          wallets file from fund-wallets.sh, and which wallet (default ../devnet/wallets.json, D)
//   CONTRACT                  an existing notary contract; default: deploy a fresh one
//   METIS_BIN                 a built metis binary; default: `cargo build`, then the binary it reports
//   NODE_URL, INDEXER_URL, PROOF_SERVER_URL   devnet endpoints (default the shifted ports 19944/18088/16300)
//   ONLY                      comma-separated scenario names to run (happy,token,reject-connect,reject-balance,
//                             wrong-network,wrong-network-config,no-wallet,timeout)
//   KEEP_TMP=1                keep the temporary directory

import { spawn, spawnSync } from 'node:child_process';
import { chmodSync, copyFileSync, cpSync, existsSync, mkdtempSync, readdirSync, readFileSync, rmSync, symlinkSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { dirname, join, resolve } from 'node:path';
import { createInterface } from 'node:readline';
import { fileURLToPath, pathToFileURL } from 'node:url';
import { chromium } from 'playwright-core';
import { MidnightWalletProvider, inMemoryPrivateStateProvider } from '@midnight-ntwrk/testkit-js';
import { deployContract } from '@midnight-ntwrk/midnight-js-contracts';
import { indexerPublicDataProvider } from '@midnight-ntwrk/midnight-js-indexer-public-data-provider';
import { httpClientProofProvider } from '@midnight-ntwrk/midnight-js-http-client-proof-provider';
import { NodeZkConfigProvider } from '@midnight-ntwrk/midnight-js-node-zk-config-provider';
import { CompiledContract } from '@midnight-ntwrk/midnight-js-protocol/v9/compact-js';
import { WebSocket } from 'ws';
import { offerTestWallets } from './wallet-bridge.mjs';

const here = dirname(fileURLToPath(import.meta.url));
const connectorDir = resolve(here, '..');
const repo = resolve(connectorDir, '..', '..');
const managed = join(repo, 'midnight', 'contract', 'managed', 'notary');
const env = {
  wallets: process.env.WALLETS ?? join(repo, 'midnight', 'devnet', 'wallets.json'),
  wallet: process.env.WALLET ?? 'D',
  node: process.env.NODE_URL ?? 'ws://127.0.0.1:19944',
  indexer: process.env.INDEXER_URL ?? 'http://127.0.0.1:18088/api/v4/graphql',
  proofServer: process.env.PROOF_SERVER_URL ?? 'http://127.0.0.1:16300',
};
const only = process.env.ONLY ? new Set(process.env.ONLY.split(',')) : undefined;
const wants = (name) => only === undefined || only.has(name);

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
/** Every line any process printed, to check the seed never shows up. */
const transcript = [];

// ----- preconditions ----------------------------------------------------------

async function health() {
  const nodeHttp = env.node.replace(/^ws/, 'http');
  const rpc = await fetch(nodeHttp, {
    method: 'POST',
    headers: { 'content-type': 'application/json' },
    body: JSON.stringify({ id: 1, jsonrpc: '2.0', method: 'chain_getHeader', params: [] }),
  }).then((r) => r.json(), () => null);
  if (!rpc?.result) die(`no node at ${nodeHttp}`);
  const idx = await fetch(env.indexer, {
    method: 'POST',
    headers: { 'content-type': 'application/json' },
    body: JSON.stringify({ query: '{ block { height } }' }),
  }).then((r) => r.json(), () => null);
  if (!idx?.data?.block) die(`no indexer at ${env.indexer}`);
  say(`devnet up: node block ${parseInt(rpc.result.number, 16)}, indexer block ${idx.data.block.height}`);
}

function build(tmp) {
  say('page: npm run build');
  if (spawnSync('npm', ['run', 'build', '--silent'], { cwd: connectorDir, stdio: ['ignore', 'inherit', 'inherit'] }).status !== 0) die('page build failed');
  let exe = process.env.METIS_BIN && resolve(process.env.METIS_BIN);
  if (!exe) {
    say('metis: cargo build');
    const r = spawnSync('cargo', ['build', '--message-format=json-render-diagnostics'], {
      cwd: repo,
      stdio: ['ignore', 'pipe', 'inherit'],
      maxBuffer: 256 * 1024 * 1024,
    });
    if (r.status !== 0) die('cargo build failed');
    exe = r.stdout
      .toString()
      .split('\n')
      .filter(Boolean)
      .map((l) => JSON.parse(l))
      .find((m) => m.reason === 'compiler-artifact' && m.target?.name === 'metis' && m.executable)?.executable;
    if (!exe) die('cargo build reported no metis binary');
  }
  // The target dir may be shared: run a private copy.
  const copy = join(tmp, 'metis');
  copyFileSync(exe, copy);
  chmodSync(copy, 0o755);
  return copy;
}

function walletSeed() {
  if (!existsSync(env.wallets)) die(`no wallets file at ${env.wallets}: set WALLETS`);
  const w = JSON.parse(readFileSync(env.wallets, 'utf8'))[env.wallet];
  if (!w?.seed) die(`wallet ${env.wallet} is not in ${env.wallets}`);
  return w.seed;
}

const quiet = { trace() {}, debug() {}, info() {}, warn() {}, error() {}, fatal() {}, child() { return quiet; } };

function walletEnv() {
  const http = env.node.replace(/^ws/, 'http');
  return {
    walletNetworkId: 'undeployed',
    networkId: 'undeployed',
    indexer: env.indexer,
    indexerWS: env.indexer.replace(/^http/, 'ws') + '/ws',
    node: http,
    nodeWS: env.node,
    proofServer: env.proofServer,
    faucet: undefined,
  };
}

// ----- a notary contract ----------------------------------------------------------

async function deployNotary(walletProvider, tmp) {
  // The generated contract imports @midnight-ntwrk/compact-runtime: give its copy our node_modules.
  const dir = join(tmp, 'notary-contract');
  cpSync(managed, join(dir, 'notary'), { recursive: true });
  symlinkSync(join(connectorDir, 'node_modules'), join(dir, 'node_modules'), 'dir');
  const module = await import(pathToFileURL(join(dir, 'notary', 'contract', 'index.js')).href);
  const compiledContract = CompiledContract.make('metis-notary', module.Contract).pipe(
    CompiledContract.withVacantWitnesses,
    CompiledContract.withCompiledFileAssets(join(dir, 'notary')),
  );
  const zkConfigProvider = new NodeZkConfigProvider(join(dir, 'notary'));
  const providers = {
    privateStateProvider: inMemoryPrivateStateProvider(),
    publicDataProvider: indexerPublicDataProvider({
      queryURL: env.indexer,
      subscriptionURL: walletEnv().indexerWS,
      webSocket: WebSocket,
    }),
    zkConfigProvider,
    proofProvider: httpClientProofProvider({ url: env.proofServer, zkConfigProvider }),
    walletProvider,
    midnightProvider: walletProvider,
    config: { networkId: 'undeployed', ttlSeconds: 3600 },
  };
  const deployed = await deployContract(providers, { compiledContract });
  return deployed.deployTxData.public.contractAddress;
}

// ----- Metis -----------------------------------------------------------------------

class MetisRun {
  constructor(bin, dataDir, args) {
    this.lines = [];
    this.times = [];
    this.t0 = Date.now();
    this.child = spawn(bin, args, { env: { ...process.env, METIS_DATA_DIR: dataDir }, stdio: ['ignore', 'pipe', 'pipe'] });
    this.waiters = [];
    const onLine = (stream) => (line) => {
      const l = `${stream}: ${line}`;
      this.lines.push(l);
      this.times.push(Date.now() - this.t0);
      transcript.push(l);
      if (process.env.VERBOSE) console.log(`    metis ${l}`);
      for (const w of [...this.waiters]) if (w.re.test(line)) { this.waiters.splice(this.waiters.indexOf(w), 1); w.resolve(line); }
    };
    createInterface({ input: this.child.stdout }).on('line', onLine('out'));
    createInterface({ input: this.child.stderr }).on('line', onLine('err'));
    this.exited = new Promise((r) => this.child.on('exit', (code) => r(code)));
  }

  /** The first line matching `re` (already printed, or to come). */
  waitFor(re, ms = 30_000) {
    const seen = this.lines.find((l) => re.test(l.slice(5)));
    if (seen) return Promise.resolve(seen.slice(5));
    return new Promise((resolve, reject) => {
      const timer = setTimeout(() => reject(new Error(`metis never printed ${re}; it printed:\n${this.lines.join('\n')}`)), ms);
      this.waiters.push({ re, resolve: (l) => { clearTimeout(timer); resolve(l); } });
    });
  }

  async url() {
    return (await this.waitFor(/^page http:\/\/127\.0\.0\.1:\d+\/notarize\?token=[0-9a-f]{64}$/)).slice(5);
  }

  async exit(ms = 400_000) {
    const timer = setTimeout(() => this.child.kill('SIGKILL'), ms);
    const code = await this.exited;
    clearTimeout(timer);
    return code;
  }

  text() {
    return this.lines.join('\n');
  }
}

function runMetis(bin, dataDir, args) {
  const r = spawnSync(bin, args, { env: { ...process.env, METIS_DATA_DIR: dataDir }, encoding: 'utf8' });
  transcript.push(r.stdout, r.stderr);
  return r;
}

// ----- the scenarios ------------------------------------------------------------------

async function main() {
  await health();
  const seed = walletSeed();
  const tmp = mkdtempSync(join(tmpdir(), 'metis-e2e-d-'));
  const metis = build(tmp);

  const browserPath = process.env.CHROMIUM;
  if (!browserPath && !process.env.PLAYWRIGHT_BROWSERS_PATH) {
    die("set PLAYWRIGHT_BROWSERS_PATH (NixOS: $(nix-build '<nixpkgs>' -A playwright-driver.browsers --no-out-link)) or CHROMIUM");
  }
  const browser = await chromium.launch({ headless: true, ...(browserPath ? { executablePath: browserPath } : {}) });
  say(`browser: ${browser.browserType().name()} ${browser.version()}`);

  say(`wallet ${env.wallet}: syncing`);
  let t = Date.now();
  const wenv = walletEnv();
  const walletProvider = await MidnightWalletProvider.build(quiet, wenv, seed);
  await walletProvider.start(true);
  say(`wallet synced in ${((Date.now() - t) / 1000).toFixed(1)} s`);

  let contract = process.env.CONTRACT;
  if (!contract) {
    t = Date.now();
    say('deploying a notary contract');
    contract = await deployNotary(walletProvider, tmp);
    say(`deployed ${contract} in ${((Date.now() - t) / 1000).toFixed(1)} s`);
  }

  // One throwaway Metis data dir with one imported task.
  const dataDir = join(tmp, 'metis-data');
  const content = `Ship v1 through a browser wallet (e2e ${new Date().toISOString()})`;
  const planify = join(tmp, 'planify.json');
  writeFileSync(
    planify,
    JSON.stringify({
      version: '2.0',
      date: new Date().toISOString(),
      labels: [],
      projects: [{ id: 'p1', name: 'Notarize e2e (option D)', color: 'blue', inbox_project: false, child_order: 1 }],
      sections: [],
      items: [{ id: 'i1', content, description: 'Notarized through the DApp Connector.', project_id: 'p1', priority: 1, child_order: 1 }],
    }),
  );
  const imported = runMetis(metis, dataDir, ['import-planify', planify]);
  if (imported.status !== 0) die(`import failed: ${imported.stderr}`);
  const { DatabaseSync } = await import('node:sqlite');
  const db = new DatabaseSync(join(dataDir, 'metis.db'), { readOnly: true });
  const taskId = db.prepare('SELECT id FROM items WHERE content = ?').get(content)?.id;
  db.close();
  if (!Number.isInteger(taskId)) die('the imported task is not in the store');

  const baseArgs = (extra = []) => [
    'notarize', '--task', String(taskId), '--browser', '--no-open', '--network', 'undeployed', '--contract', contract,
    '--indexer', env.indexer, ...extra,
  ];
  const wallet = (behaviour) => ({ id: 'metis-test-wallet', name: 'Test Wallet', walletProvider, env: wenv, behaviour });

  /** Start Metis, open its page in a fresh context with `wallets`, click the first wallet, wait for the end. */
  async function scenario(name, wallets, { click = true, extra = [], until = /data-state="(done|error)"/ } = {}) {
    const started = Date.now();
    const run = new MetisRun(metis, dataDir, baseArgs([...extra, '--out', join(tmp, `${name}.metis-proof.json`)]));
    const url = await run.url();
    const context = await browser.newContext();
    const pageErrors = [];
    const bridge = wallets.length > 0 ? await offerTestWallets(context, wallets) : { calls: [] };
    const page = await context.newPage();
    page.on('pageerror', (e) => pageErrors.push(e.message));
    page.on('console', (m) => {
      transcript.push(m.text());
      if (process.env.VERBOSE) console.log(`    page ${m.type()}: ${m.text()}`);
    });
    const response = await page.goto(url);
    check(response?.status() === 200, `${name}: page served`, String(response?.status()));
    let status;
    if (click) {
      await page.locator('button.wallet').first().click({ timeout: 15_000 });
      await page.waitForSelector('#status[data-state="done"], #status[data-state="error"]', { timeout: 360_000 });
      status = { state: await page.getAttribute('#status', 'data-state'), code: await page.getAttribute('#status', 'data-code'), text: await page.textContent('#status') };
    }
    return { run, page, context, bridge, status, pageErrors, started };
  }

  // 1. Happy path ------------------------------------------------------------------------
  if (wants('happy')) {
    say('scenario happy: notarize through the page and the test wallet');
    const s = await scenario('happy', [wallet()]);
    const code = await s.run.exit();
    const secs = ((Date.now() - s.started) / 1000).toFixed(1);
    check(s.status.state === 'done', 'happy: page says done', s.status.text);
    check(code === 0, 'happy: metis exits 0', `${code} after ${secs} s`);
    const out = s.run.text();
    const submitted = out.match(/submitting transaction ([0-9a-f]{64})/)?.[1];
    const confirmed = out.match(/notarized in block (\d+) .*transaction ([0-9a-f]{64}); confirmed by the indexer/);
    check(Boolean(submitted), 'happy: page announced the transaction before submitting', submitted);
    check(Boolean(confirmed), 'happy: metis confirmed it with the indexer', confirmed?.[0]);
    check(submitted === confirmed?.[2], "happy: the ledger's transactionHash() is the indexer's transaction hash", `${submitted} vs ${confirmed?.[2]}`);
    for (const phase of ['connecting', 'checking', 'proving', 'balancing', 'submitting', 'confirming']) {
      check(out.includes(`page: [${phase}]`), `happy: metis printed phase ${phase}`);
    }
    const methods = new Set(s.bridge.calls.map((c) => c.method));
    for (const m of ['connect', 'getConfiguration', 'getProvingProvider', 'pp.prove', 'balanceUnsealedTransaction', 'submitTransaction']) {
      check(methods.has(m), `happy: the page called the wallet's ${m}`);
    }
    check(s.pageErrors.length === 0, 'happy: no page errors', s.pageErrors.join('; '));
    const proofPath = join(tmp, 'happy.metis-proof.json');
    const proof = JSON.parse(readFileSync(proofPath, 'utf8'));
    check(proof.tx_hash === confirmed?.[2] && proof.network === 'undeployed' && proof.contract === contract, 'happy: proof file has the transaction');
    const v = runMetis(metis, dataDir, ['verify-proof', '--indexer', env.indexer, proofPath]);
    check(v.status === 0 && /✔ Valid\./.test(v.stdout), 'happy: metis verify-proof says Valid', v.stdout.trim().split('\n')[0]);
    say(`happy path took ${secs} s (process start to recorded and confirmed row)`);
    s.run.lines.forEach((l, i) => {
      if (/notarized in block|page: \[|submitting transaction|page opened/.test(l)) console.log(`    ${(s.run.times[i] / 1000).toFixed(1).padStart(6)} s  ${l.slice(5)}`);
    });
    await s.context.close();
  }

  // 2. Tokens, hosts, origins ---------------------------------------------------------------
  if (wants('token')) {
    say('scenario token: requests without the session token are refused');
    const run = new MetisRun(metis, dataDir, baseArgs(['--timeout', '20', '--out', join(tmp, 'token.json')]));
    const url = new URL(await run.url());
    const base = `${url.origin}`;
    const bad = await fetch(`${base}/notarize?token=${'0'.repeat(64)}`);
    check(bad.status === 403, 'token: a wrong token gets 403', String(bad.status));
    const none = await fetch(`${base}/session`);
    check(none.status === 403, 'token: no token gets 403', String(none.status));
    const zk = await fetch(`${base}/zk/keys/notarize.prover?token=nope`);
    check(zk.status === 403, 'token: keys need the token too', String(zk.status));
    const noOrigin = await fetch(`${base}/done`, {
      method: 'POST',
      headers: { 'content-type': 'application/json', 'x-metis-token': url.searchParams.get('token') },
      body: JSON.stringify({ txHash: 'aa'.repeat(32), txId: '00', blockHeight: 1 }),
    });
    check(noOrigin.status === 403, 'token: a POST without the page Origin gets 403', String(noOrigin.status));
    // A page from another origin (another port on 127.0.0.1) that learned the token still can't post.
    const context = await browser.newContext();
    const page = await context.newPage();
    await page.goto(`${base}/notarize?token=${'1'.repeat(64)}`);
    check((await page.content()).includes('bad or missing token'), 'token: the browser shows the refusal');
    const crossSite = await page.evaluate(async ({ base, token }) => {
      try {
        const r = await fetch(`${base}/failed`, { method: 'POST', headers: { 'content-type': 'application/json', 'x-metis-token': token }, body: '{"code":"X","message":"y"}' });
        return `HTTP ${r.status}`;
      } catch (e) {
        return `blocked: ${e.message}`;
      }
    }, { base: base.replace('127.0.0.1', 'localhost'), token: url.searchParams.get('token') });
    check(/blocked|HTTP 4/.test(crossSite), 'token: a cross-origin page with the token is refused', crossSite);
    await context.close();
    run.child.kill('SIGTERM');
    await run.exit(10_000);
  }

  // 3. The user declines -----------------------------------------------------------------------
  for (const [name, step] of [['reject-connect', 'connect'], ['reject-balance', 'balance']]) {
    if (!wants(name)) continue;
    say(`scenario ${name}: the user declines at ${step}`);
    const s = await scenario(name, [wallet({ reject: step })]);
    const code = await s.run.exit();
    check(s.status.state === 'error' && s.status.code === 'REJECTED', `${name}: page shows REJECTED`, `${s.status.code}: ${s.status.text}`);
    check(code === 1, `${name}: metis exits 1`, String(code));
    check(/not notarized: .*\(REJECTED\)/.test(s.run.text()), `${name}: metis records the rejection`);
    check(!/submitting transaction/.test(s.run.text()), `${name}: nothing was submitted`);
    await s.context.close();
  }

  // 4. Wrong network ------------------------------------------------------------------------------
  for (const [name, behaviour] of [['wrong-network', { expectNetwork: 'preview' }], ['wrong-network-config', { reportNetwork: 'preview' }]]) {
    if (!wants(name)) continue;
    say(`scenario ${name}: the wallet is on preview`);
    const s = await scenario(name, [wallet(behaviour)]);
    const code = await s.run.exit();
    check(s.status.state === 'error' && s.status.code === 'WRONG_NETWORK', `${name}: page shows WRONG_NETWORK`, `${s.status.code}: ${s.status.text}`);
    check(code === 1 && /\(WRONG_NETWORK\)/.test(s.run.text()), `${name}: metis records it and exits 1`, String(code));
    await s.context.close();
  }

  // 5. No wallet, then the page is closed -----------------------------------------------------------
  if (wants('no-wallet')) {
    say('scenario no-wallet: a browser without a Midnight wallet; the user closes the page');
    const s = await scenario('no-wallet', [], { click: false });
    await s.page.waitForSelector('#status[data-state="no-wallet"]', { timeout: 15_000 });
    check((await s.page.textContent('#status')).includes('No Midnight wallet found'), 'no-wallet: page says no wallet');
    await s.run.waitFor(/page: \[no-wallet\]/);
    check(true, 'no-wallet: metis was told');
    await s.page.close({ runBeforeUnload: true });
    await s.run.waitFor(/page closed or reloading/, 10_000);
    const code = await s.run.exit(60_000);
    check(code === 1 && /closed before a transaction was sent/.test(s.run.text()), 'no-wallet: page closed -> metis gives up after the grace period', String(code));
    await s.context.close();
  }

  // 6. Nobody opens the page --------------------------------------------------------------------------
  if (wants('timeout')) {
    say('scenario timeout: nobody opens the page');
    const run = new MetisRun(metis, dataDir, baseArgs(['--timeout', '3', '--out', join(tmp, 'timeout.json')]));
    const url = await run.url();
    const code = await run.exit(30_000);
    check(code === 1 && /timed out after 3 s/.test(run.text()), 'timeout: metis gives up and exits 1', String(code));
    const after = await fetch(url).then((r) => r.status, () => 'refused');
    check(after === 'refused', 'timeout: the server is gone afterwards', String(after));
  }

  await browser.close();
  await walletProvider.stop();
  // testkit-js also writes its log to ./logs/tests/.
  const logDir = join(connectorDir, 'logs', 'tests');
  const logs = existsSync(logDir) ? readdirSync(logDir).map((f) => readFileSync(join(logDir, f), 'utf8')) : [];
  check(![...transcript, ...logs].join('\n').includes(seed), 'the seed appears in no output or log');
  if (process.env.KEEP_TMP) say(`kept ${tmp}`);
  else rmSync(tmp, { recursive: true, force: true });
  say(failures === 0 ? 'all checks passed' : `${failures} check(s) failed`);
  process.exit(failures === 0 ? 0 : 1);
}

main().catch((e) => {
  console.error(e);
  process.exit(2);
});
