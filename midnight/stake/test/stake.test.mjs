// Execution tests for habit_stake.compact: `npm test` (node --test).
import { describe, it, beforeEach } from 'node:test';
import assert from 'node:assert/strict';
import {
  StakeContract,
  stakeParams,
  pureCircuits,
  SettleMode,
  Forfeit,
  Outcome,
  REFEREE,
  NIGHT_HEX,
  bytes,
  hex,
  userAddr,
  offerFor,
  checkTx,
  HOUR,
  DAY,
  WEEK,
  GRACE,
  ZERO,
} from './harness.mjs';

const rejects = (promise, message) =>
  assert.rejects(promise, (e) => {
    assert.match(String(e?.message ?? e), new RegExp(message));
    return true;
  });

const T0 = 1_800_000_000n;
const MAX_U64 = (1n << 64n) - 1n;

describe('stake', () => {
  let c;
  beforeEach(async () => {
    c = await StakeContract.deploy({ time: T0 });
  });

  it('records the stake and takes per_week * weeks NIGHT', async () => {
    const p = stakeParams(T0);
    const { ne, offer } = await c.stake(p);
    assert.deepEqual(ne, { into: 4_000_000n, out: 0n, claims: [] });
    // the wallet must spend 4 NIGHT of UTXOs into the transaction
    assert.deepEqual(offer, { inputs: [{ value: 4_000_000n, type: NIGHT_HEX }], outputs: [] });
    assert.equal(c.balance, 4_000_000n);
    const s = c.ledger.stakes.lookup(p.id);
    assert.equal(hex(s.staker.bytes), hex(p.staker.bytes));
    assert.equal(hex(s.referee), hex(p.referee));
    assert.equal(s.mode, SettleMode.referee);
    assert.equal(s.forfeit, Forfeit.address);
    assert.equal(hex(s.forfeit_to.bytes), hex(p.forfeitTo.bytes));
    assert.equal(s.per_week, p.perWeek);
    assert.equal(s.start, T0);
    assert.equal(s.weeks, 4n);
    assert.equal(s.grace, GRACE);
    assert.equal(c.ledger.outcomes.lookup(p.id).size(), 0n);
  });

  it('accepts the extremes: 52 weeks of 2^64-1 STAR, 1 week, start 8 weeks ahead', async () => {
    const big = stakeParams(T0, { perWeek: MAX_U64, weeks: 52 });
    const { ne } = await c.stake(big);
    assert.equal(ne.into, MAX_U64 * 52n);
    assert.equal(pureCircuits.total_of(MAX_U64, 52n), MAX_U64 * 52n);
    await c.stake(stakeParams(T0, { weeks: 1 }));
    await c.stake(stakeParams(T0 + 8n * WEEK));
    // a stake whose first week began up to 7 days ago is still accepted
    await c.stake(stakeParams(T0 - WEEK + 1n));
  });

  it('refuses invalid stakes', async () => {
    const bad = [
      [{ id: ZERO }, 'zero stake id'],
      [{ mode: SettleMode.self_settle }, 'self-settle mode not available'],
      [{ referee: ZERO }, 'zero referee'],
      [{ staker: { bytes: ZERO } }, 'zero staker address'],
      [{ forfeitTo: { bytes: ZERO } }, 'zero forfeit address'],
      [{ forfeit: Forfeit.lock }, 'forfeit address given with lock'],
      [{ perWeek: 0n }, 'zero amount'],
      [{ weeks: 0 }, 'weeks must be 1..52'],
      [{ weeks: 53 }, 'weeks must be 1..52'],
      [{ grace: HOUR - 1n }, 'grace out of range'],
      [{ grace: 14n * DAY + 1n }, 'grace out of range'],
      [{ start: T0 + 8n * WEEK + 1n }, 'start too far ahead'],
      [{ start: T0 - WEEK }, 'first week already over'],
      [{ start: 1n << 41n }, 'start out of range'],
      [{ start: 0n }, 'start out of range'],
    ];
    for (const [o, msg] of bad) await rejects(c.stake(stakeParams(T0, o)), msg);
    assert.equal(c.balance, 0n);
  });

  it('refuses a taken id', async () => {
    const p = stakeParams(T0);
    await c.stake(p);
    await rejects(c.stake({ ...p, staker: userAddr(0xa2) }), 'stake id taken');
  });

  it('lock mode needs no forfeit address', async () => {
    await c.stake(stakeParams(T0, { forfeit: Forfeit.lock, forfeitTo: { bytes: ZERO } }));
  });
});

describe('settle and expire', () => {
  let c, p;
  beforeEach(async () => {
    c = await StakeContract.deploy({ time: T0 });
    p = stakeParams(T0);
    await c.stake(p);
  });

  it('settle met pays the week to the staker', async () => {
    c.time = StakeContract.weekEnd(p, 0);
    const { ne, offer } = await c.settle(REFEREE, p.id, 0, true);
    assert.equal(ne.into, 0n);
    assert.equal(ne.out, 1_000_000n);
    assert.equal(ne.claims.length, 1);
    assert.deepEqual(ne.claims[0].to, { tag: 'user', address: hex(p.staker.bytes) });
    assert.equal(ne.claims[0].value, 1_000_000n);
    // the transaction must carry exactly this UTXO output, no inputs
    assert.deepEqual(offer, {
      inputs: [],
      outputs: [{ value: 1_000_000n, owner: hex(p.staker.bytes), type: NIGHT_HEX }],
    });
    assert.equal(c.outcome(p.id, 0), Outcome.met);
    assert.equal(c.balance, 3_000_000n);
  });

  it('settle missed pays the week to the forfeit address', async () => {
    c.time = StakeContract.weekEnd(p, 1) + GRACE - 1n; // last second of grace
    const { ne } = await c.settle(REFEREE, p.id, 1, false);
    assert.deepEqual(ne.claims[0].to, { tag: 'user', address: hex(p.forfeitTo.bytes) });
    assert.equal(ne.out, 1_000_000n);
    assert.equal(c.outcome(p.id, 1), Outcome.missed);
    assert.equal(c.balance, 3_000_000n);
  });

  it('settle missed in lock mode keeps the NIGHT in the contract', async () => {
    const l = stakeParams(T0, { forfeit: Forfeit.lock, forfeitTo: { bytes: ZERO } });
    await c.stake(l);
    c.time = StakeContract.weekEnd(l, 0);
    const { ne } = await c.settle(REFEREE, l.id, 0, false);
    assert.deepEqual(ne, { into: 0n, out: 0n, claims: [] });
    assert.equal(c.outcome(l.id, 0), Outcome.missed);
    assert.equal(c.balance, 8_000_000n);
    // the locked week can't be paid again by anyone
    c.time = StakeContract.graceEnd(l, 0);
    await rejects(c.expire(l.id, 0), 'week already settled');
    await rejects(c.settle(REFEREE, l.id, 0, true), 'week already settled');
  });

  it('a week settles at most once', async () => {
    c.time = StakeContract.weekEnd(p, 0);
    await c.settle(REFEREE, p.id, 0, false);
    await rejects(c.settle(REFEREE, p.id, 0, true), 'week already settled');
    await rejects(c.settle(REFEREE, p.id, 0, false), 'week already settled');
    c.time = StakeContract.graceEnd(p, 0);
    await rejects(c.expire(p.id, 0), 'week already settled');
    assert.equal(c.balance, 3_000_000n);
  });

  it('refuses anyone but the referee', async () => {
    c.time = StakeContract.weekEnd(p, 0);
    await rejects(c.settle(bytes(0xcc), p.id, 0, false), 'not the referee');
    // the referee id itself is not the secret
    await rejects(c.settle(p.referee, p.id, 0, false), 'not the referee');
    await rejects(c.call('settle', {}, p.id, 0n, false), 'no referee secret');
    assert.equal(c.outcome(p.id, 0), undefined);
  });

  it('settle only between the week end and the end of its grace period', async () => {
    c.time = StakeContract.weekEnd(p, 0) - 1n;
    await rejects(c.settle(REFEREE, p.id, 0, false), 'week not over');
    c.time = StakeContract.graceEnd(p, 0);
    await rejects(c.settle(REFEREE, p.id, 0, false), 'grace period over');
  });

  it('expire is refused before the grace period is over', async () => {
    c.time = StakeContract.weekEnd(p, 0);
    await rejects(c.expire(p.id, 0), 'grace period not over');
    c.time = StakeContract.graceEnd(p, 0) - 1n;
    await rejects(c.expire(p.id, 0), 'grace period not over');
  });

  it('expire after the grace period counts the week as met', async () => {
    c.time = StakeContract.graceEnd(p, 2);
    const { ne } = await c.expire(p.id, 2);
    assert.deepEqual(ne.claims[0].to, { tag: 'user', address: hex(p.staker.bytes) });
    assert.equal(ne.out, 1_000_000n);
    assert.equal(c.outcome(p.id, 2), Outcome.expired);
    await rejects(c.expire(p.id, 2), 'week already settled');
  });

  it('expire pays the staker even in lock mode', async () => {
    const l = stakeParams(T0, { forfeit: Forfeit.lock, forfeitTo: { bytes: ZERO } });
    await c.stake(l);
    c.time = StakeContract.graceEnd(l, 0);
    const { ne } = await c.expire(l.id, 0);
    assert.deepEqual(ne.claims[0].to, { tag: 'user', address: hex(l.staker.bytes) });
  });

  it('refuses a wrong week or stake', async () => {
    c.time = StakeContract.graceEnd(p, 10);
    await rejects(c.settle(REFEREE, p.id, 4, true), 'no such week');
    await rejects(c.expire(p.id, 4), 'no such week');
    await rejects(c.expire(p.id, 255), 'no such week');
    await rejects(c.expire(bytes(0xfe), 0), 'no such stake');
    await rejects(c.settle(REFEREE, bytes(0xfe), 0, true), 'no such stake');
  });

  it('weeks of one stake settle in any order', async () => {
    c.time = StakeContract.graceEnd(p, 3);
    await c.expire(p.id, 3);
    await c.expire(p.id, 0);
    await c.expire(p.id, 2);
    await c.expire(p.id, 1);
    assert.equal(c.balance, 0n);
  });
});

describe('accounting', () => {
  it('a stake pays out exactly what it took in, and never another stake\'s NIGHT', async () => {
    const c = await StakeContract.deploy({ time: T0 });
    const a = stakeParams(T0, { perWeek: 7n, weeks: 52 });
    const b = stakeParams(T0, { perWeek: 1_000n, weeks: 3, staker: userAddr(0xa2), referee: pureCircuits.referee_id(bytes(0xbc)) });
    const l = stakeParams(T0, { perWeek: 5n, weeks: 10, forfeit: Forfeit.lock, forfeitTo: { bytes: ZERO } });
    await c.stake(a);
    await c.stake(b);
    await c.stake(l);
    const total = 7n * 52n + 3_000n + 50n;
    assert.equal(c.balance, total);

    // a: referee settles even weeks (met on multiples of 4, else missed),
    // odd weeks expire. l: every week missed (locked).
    for (let k = 0; k < 52; k++) {
      if (k % 2 === 0) {
        c.time = StakeContract.weekEnd(a, k);
        await c.settle(REFEREE, a.id, k, k % 4 === 0);
      } else {
        c.time = StakeContract.graceEnd(a, k);
        await c.expire(a.id, k);
      }
      if (k < 10) {
        c.time = StakeContract.weekEnd(l, k);
        await c.settle(REFEREE, l.id, k, false);
      }
    }
    // b's referee is someone else: A's referee secret can't touch it
    c.time = StakeContract.weekEnd(b, 0);
    await assert.rejects(c.settle(REFEREE, b.id, 0, true), /not the referee/);
    await c.settle(bytes(0xbc), b.id, 0, false);

    const paidTo = (addr) => c.paid.filter((x) => x.to === hex(addr.bytes)).reduce((s, x) => s + x.value, 0n);
    assert.equal(paidTo(a.staker), 7n * (13n + 26n)); // 13 met + 26 expired
    assert.equal(paidTo(a.forfeitTo), 7n * 13n + 1_000n); // a's 13 missed + b's week 0
    assert.equal(paidTo(b.staker), 0n);
    // left: b's two open weeks + l's 50 STAR locked for good
    assert.equal(c.balance, 2_000n + 50n);
    for (let k = 0; k < 52; k++) assert.notEqual(c.outcome(a.id, k), undefined);
  });
});

describe('transaction model', () => {
  it('an underfunded stake transaction is rejected, an overfunded one loses the surplus', async () => {
    const c = await StakeContract.deploy({ time: T0 });
    const { ne } = await c.stake(stakeParams(T0));
    assert.throws(() => checkTx(ne, offerFor(ne, { funding: ne.into - 1n })), /BalanceCheckOverspend/);
    // with change the transaction balances exactly
    assert.equal(checkTx(ne, offerFor(ne, { funding: ne.into + 5n })), 0n);
    // without the change output the ledger still accepts it: 5 STAR vanish
    assert.equal(checkTx(ne, { inputs: [{ value: ne.into + 5n, type: NIGHT_HEX }], outputs: [] }), 5n);
  });

  it('a settle transaction must pay the claimed address exactly', async () => {
    const c = await StakeContract.deploy({ time: T0 });
    const p = stakeParams(T0);
    await c.stake(p);
    c.time = StakeContract.weekEnd(p, 0);
    const { ne } = await c.settle(REFEREE, p.id, 0, true);
    const to = hex(p.staker.bytes);
    assert.throws(() => checkTx(ne, { inputs: [], outputs: [] }), /RealUnshieldedSpendsSubsetCheckFailure/);
    assert.throws(() => checkTx(ne, { inputs: [], outputs: [{ value: 1_000_000n, owner: 'ab'.repeat(32), type: NIGHT_HEX }] }), /Overspend|Subset/);
    assert.throws(() => checkTx(ne, { inputs: [], outputs: [{ value: 999_999n, owner: to, type: NIGHT_HEX }] }), /Subset/);
    assert.equal(checkTx(ne, { inputs: [], outputs: [{ value: 1_000_000n, owner: to, type: NIGHT_HEX }] }), 0n);
  });

  it('compact-runtime itself does not track the contract balance', async () => {
    const c = await StakeContract.deploy({ time: T0 });
    const p = stakeParams(T0);
    await c.stake(p);
    c.time = StakeContract.weekEnd(p, 0);
    const { res } = await c.settle(REFEREE, p.id, 0, true);
    // The send ran although the call context's balance (what the kernel's
    // balance ops read, CallContext.balance) is empty: the runtime checks
    // nothing about funds. The ledger does, when it applies the call.
    const block = res.context.callContext.currentQueryContext.block;
    assert.ok(block.balance instanceof Map);
    assert.equal(block.balance.size, 0);
  });
});
