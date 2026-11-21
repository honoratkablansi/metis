// Runs the compiled habit contract (../managed/habit) in-process with
// @midnight-ntwrk/compact-runtime, modelled on midnight/team/test/harness.mjs:
// each call gets a fresh circuit context carrying the ledger state of the
// previous successful call and an explicit block time (seconds).
import * as rt from '@midnight-ntwrk/compact-runtime';
// HABIT_VARIANT=habit_poseidon runs the Poseidon-leaf variant instead.
export const VARIANT = process.env.HABIT_VARIANT ?? 'habit';
const { Contract, ledger, pureCircuits } = await import(`../managed/${VARIANT}/contract/index.js`);

export { pureCircuits, rt };

export const DAY = 86_400n;
export const WEEK_DAYS = 7n;
export const GRACE = 2n * DAY;
export const ZERO = new Uint8Array(32);
export const bytes = (n) => new Uint8Array(32).fill(n);
export const hex = (b) => Buffer.from(b).toString('hex');

// Private state per call:
//   seal:   { key, ticks, target }
//   streak: { key, firstDay, weeks: [{ ticks, target }], root?, paths? }
// week_path looks the leaf up in the list of sealed leaves kept by the
// Habits instance (index known), unless `paths` overrides it; streak_root is
// the current root unless `root` overrides it.
export function makeWitnesses(book) {
  return {
    seal_opening: ({ privateState: ps }) => [ps, { key: ps.key, ticks: ps.ticks, target: ps.target }],
    habit_key: ({ privateState: ps }) => [ps, ps.key],
    first_day: ({ privateState: ps }) => [ps, ps.firstDay],
    week_opening: ({ privateState: ps }, i) => {
      const w = ps.weeks[Number(i)];
      if (!w) throw new Error(`no opening for week ${i}`);
      return [ps, w];
    },
    week_path: ({ privateState: ps, ledger: l }, leaf) => {
      if (ps.paths?.[hex(leaf)]) return [ps, ps.paths[hex(leaf)]];
      const index = book.get(hex(leaf));
      // A leaf that was never sealed: return a path for slot 0, which the
      // circuit must reject (its root won't match).
      return [ps, l.seals.pathForLeaf(index ?? 0n, leaf)];
    },
    streak_root: ({ privateState: ps, ledger: l }) => [ps, ps.root ?? l.seals.root()],
  };
}

// One habit: a secret key and its weekly openings.
export class Habit {
  constructor(tag) {
    this.key = bytes(0x40 + tag);
  }
  leaf(day, ticks, target) {
    return pureCircuits.leaf_v2(this.key, BigInt(day), BigInt(ticks), BigInt(target));
  }
  tag(nonce) {
    return pureCircuits.habit_tag(this.key, nonce);
  }
}

export class Habits {
  static async deploy({ time = 1_800_000_000n } = {}) {
    const h = new Habits();
    h.book = new Map(); // leaf hex -> slot index
    h.contract = new Contract(makeWitnesses(h.book));
    h.address = rt.dummyContractAddress();
    h.cpk = '00'.repeat(32);
    h.time = time;
    const res = await h.contract.initialState(rt.createConstructorContext({}, h.cpk));
    h.state = res.currentContractState.data;
    return h;
  }

  async call(name, ps, ...args) {
    const ctx = rt.createCircuitContext({
      circuitId: name,
      contractAddress: this.address,
      coinPublicKeyOrZswapState: this.cpk,
      contractState: this.state,
      privateState: ps,
      time: Number(this.time),
    });
    const res = await this.contract.circuits[name](ctx, ...args);
    this.state = res.context.callContext.currentQueryContext.state;
    this.last = res;
    return res;
  }

  get ledger() {
    return ledger(this.state);
  }

  // Seal habit h's week `day` with ticks/target at the current block time.
  async seal(h, day, ticks, target) {
    const index = this.ledger.seals.firstFree();
    const res = await this.call('seal', { key: h.key, ticks: BigInt(ticks), target: BigInt(target) }, BigInt(day));
    this.book.set(hex(h.leaf(day, ticks, target)), index);
    return res;
  }

  // Seal at the end of that week (last day, noon UTC).
  async sealOnTime(h, day, ticks, target) {
    this.time = BigInt(day) * DAY + 6n * DAY + 43_200n;
    return this.seal(h, day, ticks, target);
  }

  // Prove a streak of weeks.length weeks with circuit streak4 or streak8.
  streak(n, h, firstDay, weeks, { minTarget = 1n, notBefore = 0n, nonce = bytes(0x99), count = weeks.length, ...extra } = {}) {
    const ps = {
      key: h.key,
      firstDay: BigInt(firstDay),
      weeks: weeks.map(([ticks, target]) => ({ ticks: BigInt(ticks), target: BigInt(target) })),
      ...extra,
    };
    // Unused slots still need an opening for the witness (never checked).
    while (ps.weeks.length < n) ps.weeks.push({ ticks: 0n, target: 0n });
    return this.call(`streak${n}`, ps, BigInt(count), BigInt(minTarget), BigInt(notBefore), nonce);
  }
}

// Week day (days since 1970-01-01) of a date string, e.g. '2027-01-04'.
export const dayOf = (iso) => BigInt(Date.parse(`${iso}T00:00:00Z`) / 1000) / DAY;
