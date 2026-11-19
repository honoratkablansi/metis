// Fund new test wallets on the local devnet (network `undeployed`) from the
// dev preset's pre-funded genesis wallet, and register them for DUST so they
// can pay fees. Development only: the genesis seed is public knowledge.
//
//   node dist/devnet-fund.js --out <wallets.json> --names A,B,C [options]
//
//   --out <file>           JSON file to write; wallets already in it are reused
//                          (topped up and registered if needed), not replaced
//   --names A,B,...        wallet names (keys in the file)
//   --amount <NIGHT>       NIGHT per wallet (whole tokens, default 1000)
//   --node ws://…          default ws://127.0.0.1:19944
//   --indexer http://…     default http://127.0.0.1:18088/api/v4/graphql
//   --proof-server http://… default http://127.0.0.1:16300
//   --genesis-seed <hex>   default 00…01 (the dev preset pre-funds seeds 00…01 to 00…04)
//
// One wallet at a time, one transaction at a time. Seeds are written to the
// output file (mode 0600) and never printed.

import { randomBytes } from 'node:crypto';
import { chmodSync, existsSync, readFileSync, renameSync, writeFileSync } from 'node:fs';
import { MidnightBech32m, UnshieldedAddress } from '@midnightntwrk/wallet-sdk-address-format';
import { isAwaiting } from '@midnightntwrk/wallet-sdk-facade';
import {
  NIGHT,
  address,
  balances,
  hexToBytes,
  openWallet,
  registerDust,
  unregisteredNight,
  waitFor,
  waitSynced,
  type Endpoints,
  type Wallet,
} from './wallet.js';

const NETWORK = 'undeployed';
const DEV_GENESIS_SEED = '0000000000000000000000000000000000000000000000000000000000000001';
const NIGHT_DECIMALS = 1_000_000n;
const NOTE =
  'DEVNET ONLY. Test wallets for the local Metis devnet (network "undeployed"). These seeds are not secret and must never hold anything of value or be used on preview, preprod or mainnet.';

type Entry = { seed: string; address: string };

function args(argv: string[]) {
  const get = (flag: string, fallback?: string) => {
    const at = argv.indexOf(flag);
    if (at < 0) return fallback;
    const v = argv[at + 1];
    if (v === undefined) throw new Error(`${flag} needs a value`);
    return v;
  };
  const out = get('--out');
  const names = get('--names')
    ?.split(',')
    .map((n) => n.trim())
    .filter(Boolean);
  if (!out || !names || names.length === 0) {
    throw new Error('usage: devnet-fund.js --out <wallets.json> --names A,B,... [--amount NIGHT] [--node URL] [--indexer URL] [--proof-server URL]');
  }
  const amount = BigInt(get('--amount', '1000')!) * NIGHT_DECIMALS;
  const indexer = get('--indexer', 'http://127.0.0.1:18088/api/v4/graphql')!;
  const ep: Endpoints = {
    networkId: NETWORK,
    nodeWs: get('--node', 'ws://127.0.0.1:19944')!,
    indexerHttp: indexer,
    indexerWs: `${indexer.replace(/^http/, 'ws').replace(/\/+$/, '')}/ws`,
    proving: { kind: 'http', url: get('--proof-server', 'http://127.0.0.1:16300')! },
  };
  return { out, names, amount, ep, genesisSeed: get('--genesis-seed', DEV_GENESIS_SEED)! };
}

function readFile(path: string): Record<string, Entry> {
  if (!existsSync(path)) return {};
  const raw = JSON.parse(readFileSync(path, 'utf8')) as Record<string, unknown>;
  const entries: Record<string, Entry> = {};
  for (const [k, v] of Object.entries(raw)) {
    if (k.startsWith('_')) continue;
    const e = v as Partial<Entry>;
    if (typeof e.seed === 'string' && typeof e.address === 'string') entries[k] = { seed: e.seed, address: e.address };
  }
  return entries;
}

function writeFile(path: string, entries: Record<string, Entry>): void {
  const tmp = `${path}.tmp`;
  writeFileSync(tmp, `${JSON.stringify({ _note: NOTE, ...entries }, null, 2)}\n`, { mode: 0o600 });
  chmodSync(tmp, 0o600);
  renameSync(tmp, path);
}

const log = (msg: string) => process.stderr.write(`${new Date().toISOString().slice(11, 19)} ${msg}\n`);
const night = (v: bigint) => `${v / NIGHT_DECIMALS} NIGHT`;

async function send(genesis: Wallet, to: string, amount: bigint): Promise<string> {
  const receiverAddress = MidnightBech32m.parse(to).decode(UnshieldedAddress, NETWORK);
  const recipe = await genesis.facade.transferTransaction(
    [{ type: 'unshielded', outputs: [{ type: NIGHT(), receiverAddress, amount }] }],
    { ttl: new Date(Date.now() + 30 * 60 * 1000) },
  );
  const signed = await genesis.facade.signRecipe(recipe, (payload) => genesis.keystore.signDataAsync(payload));
  const tx = await genesis.facade.finalizeRecipe(signed);
  return genesis.facade.submitTransaction(tx);
}

async function main(): Promise<void> {
  const { out, names, amount, ep, genesisSeed } = args(process.argv.slice(2));
  const entries = readFile(out);

  log(`genesis wallet: syncing`);
  const genesis = await openWallet(ep, hexToBytes(genesisSeed));
  const g = balances(await waitSynced(genesis, 300_000));
  log(`genesis wallet ${address(genesis)}: ${night(g.night)}, DUST ${g.dust}`);
  if (g.night < amount * BigInt(names.length)) throw new Error('the genesis wallet does not hold enough NIGHT');

  try {
    for (const name of names) {
      const t0 = Date.now();
      const existing = entries[name];
      const seed = existing ? hexToBytes(existing.seed) : new Uint8Array(randomBytes(32));
      const w = await openWallet(ep, seed);
      try {
        const addr = address(w);
        if (existing && existing.address !== addr) throw new Error(`${name}: the address in ${out} doesn't match its seed`);
        entries[name] = { seed: Buffer.from(seed).toString('hex'), address: addr };
        writeFile(out, entries);
        let s = await waitSynced(w, 300_000);
        log(`${name} ${addr}: ${night(balances(s).night)}, DUST ${balances(s).dust}`);

        if (balances(s).night < amount) {
          const txId = await send(genesis, addr, amount - balances(s).night);
          log(`${name}: sent ${night(amount - balances(s).night)} (tx ${txId}); waiting for it to arrive`);
          s = await waitFor(w, (st) => balances(st).night >= amount, 180_000, `${name}'s NIGHT`);
          log(`${name}: received; waiting for the genesis wallet to settle`);
          // One transaction at a time: let the genesis wallet settle this one first.
          await waitFor(genesis, (st) => !st.lifecycle.some(isAwaiting), 120_000, 'the genesis wallet to settle');
        }

        if (unregisteredNight(s).length > 0) {
          log(`${name}: registering for DUST (waits until enough DUST has accrued for the fee)`);
          const txId = await registerDust(w, s);
          log(`${name}: DUST registration submitted (tx ${txId}); waiting for DUST`);
        }
        s = await waitFor(w, (st) => unregisteredNight(st).length === 0 && balances(st).dust > 0n, 300_000, `${name}'s DUST`);
        log(`${name}: ready: ${night(balances(s).night)}, DUST ${balances(s).dust} (${Math.round((Date.now() - t0) / 1000)} s)`);
      } finally {
        await w.facade.stop();
      }
    }
  } finally {
    await genesis.facade.stop();
  }
  log(`wrote ${out}`);
}

main().then(
  () => process.exit(0),
  (err: unknown) => {
    log(`error: ${err instanceof Error ? err.message : String(err)}`);
    process.exit(1);
  },
);
