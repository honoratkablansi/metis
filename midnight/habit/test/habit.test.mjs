// Execution tests for habit.compact (H6 spike): `npm test` (node --test).
import { describe, it, beforeEach } from 'node:test';
import assert from 'node:assert/strict';
import { Habits, Habit, DAY, GRACE, bytes, hex, dayOf, VARIANT } from './harness.mjs';

const rejects = (promise, message) =>
  assert.rejects(promise, (e) => {
    assert.match(String(e?.message ?? e), new RegExp(message));
    return true;
  });

const RUN = new Habit(1);
const READ = new Habit(2);
const D0 = dayOf('2027-01-04'); // a Monday
const wk = (i) => D0 + 7n * BigInt(i);

describe('leaf v2 and tag', () => {
  it('leaf v2 = SHA-256(pad32(domain) ‖ key ‖ day u32 LE ‖ ticks u8 ‖ target u8)', { skip: VARIANT !== 'habit' }, async () => {
    const { createHash } = await import('node:crypto');
    const dom = Buffer.alloc(32);
    dom.write('metis:habit:leaf:v2');
    const day = Buffer.alloc(4);
    day.writeUInt32LE(Number(D0));
    const pre = Buffer.concat([dom, Buffer.from(RUN.key), day, Buffer.from([5, 4])]);
    assert.equal(hex(RUN.leaf(D0, 5, 4)), createHash('sha256').update(pre).digest('hex'));
  });
  it('the tag depends on habit and nonce', () => {
    assert.equal(hex(RUN.tag(bytes(1))), hex(RUN.tag(bytes(1))));
    assert.notEqual(hex(RUN.tag(bytes(1))), hex(RUN.tag(bytes(2))));
    assert.notEqual(hex(RUN.tag(bytes(1))), hex(READ.tag(bytes(1))));
  });
});

describe('seal: deadline by block time', () => {
  let h;
  beforeEach(async () => {
    h = await Habits.deploy();
  });
  it('accepted from the week start until 7 days + grace', async () => {
    h.time = D0 * DAY;
    await h.seal(RUN, D0, 3, 3);
    h.time = (D0 + 7n) * DAY + GRACE - 1n;
    await h.seal(READ, D0, 3, 3);
    assert.equal(h.ledger.seals.firstFree(), 2n);
  });
  it('rejected before the week starts', async () => {
    h.time = D0 * DAY - 1n;
    await rejects(h.seal(RUN, D0, 3, 3), 'week has not started');
  });
  it('rejected once the grace period is over (late seal)', async () => {
    h.time = (D0 + 7n) * DAY + GRACE;
    await rejects(h.seal(RUN, D0, 3, 3), 'sealed too late');
    assert.equal(h.ledger.seals.firstFree(), 0n);
  });
  it('the transcript shows the day and the leaf, not the key or ticks', async () => {
    h.time = D0 * DAY + 10n;
    const res = await h.seal(RUN, D0, 5, 4);
    const pd = res.context.callProofDataTrace.at(-1);
    const pub = JSON.stringify(pd.publicTranscript, (_, x) => (typeof x === 'bigint' ? x.toString() : x instanceof Uint8Array ? hex(x) : x));
    assert.ok(!pub.includes(hex(RUN.key)), 'key not in the public transcript');
  });
});

for (const n of [4, 8]) {
  describe(`streak${n}`, () => {
    let h;
    beforeEach(async () => {
      h = await Habits.deploy();
      // RUN: n met weeks from D0 (target 3, 3-5 ticks); READ interleaved.
      for (let i = 0; i < n; i++) {
        await h.sealOnTime(RUN, wk(i), 3 + (i % 3), 3);
        await h.sealOnTime(READ, wk(i), 1, 2); // unmet every week
      }
    });
    const met = () => Array.from({ length: n }, (_, i) => [3 + (i % 3), 3]);

    it(`accepts ${n} consecutive met weeks; returns the tag for the nonce`, async () => {
      const res = await h.streak(n, RUN, D0, met(), { nonce: bytes(7) });
      assert.equal(hex(res.result), hex(RUN.tag(bytes(7))));
    });
    it('accepts any count up to the maximum (unused slots unchecked)', async () => {
      await h.streak(n, RUN, wk(1), met().slice(1, n - 1));
      await h.streak(n, RUN, wk(n - 1), met().slice(n - 1));
    });
    it('accepts a proof against an older root in the history', async () => {
      const before = h.ledger; // the ledger view at the old root
      const old = before.seals.root();
      const paths = {};
      met().forEach(([t, g], i) => {
        const leaf = RUN.leaf(wk(i), t, g);
        paths[hex(leaf)] = before.seals.pathForLeaf(h.book.get(hex(leaf)), leaf);
      });
      await h.sealOnTime(READ, wk(n), 1, 2);
      assert.notEqual(h.ledger.seals.root().field, old.field);
      await h.streak(n, RUN, D0, met(), { root: old, paths });
      // the old paths don't match the new root
      await rejects(h.streak(n, RUN, D0, met(), { paths }), 'week not sealed');
    });
    it('rejects a gap week (a week that was never sealed)', async () => {
      const g = await Habits.deploy();
      for (let i = 0; i < n; i++) if (i !== 2) await g.sealOnTime(RUN, wk(i), 3, 3);
      await rejects(g.streak(n, RUN, D0, Array(n).fill([3, 3])), 'week not sealed');
      // and the weeks on either side don't join up
      await g.streak(n, RUN, wk(3), Array(n - 3).fill([3, 3]));
    });
    it('rejects a week of a different habit', async () => {
      const g = await Habits.deploy();
      for (let i = 0; i < n; i++) await g.sealOnTime(i === 1 ? READ : RUN, wk(i), 3, 3);
      await rejects(g.streak(n, RUN, D0, Array(n).fill([3, 3])), 'week not sealed');
      await rejects(g.streak(n, READ, D0, Array(n).fill([3, 3])), 'week not sealed');
    });
    it('rejects an unmet week, honest or lying about it', async () => {
      const g = await Habits.deploy();
      for (let i = 0; i < n; i++) await g.sealOnTime(RUN, wk(i), i === n - 1 ? 2 : 3, 3);
      const honest = Array(n).fill([3, 3]);
      honest[n - 1] = [2, 3];
      await rejects(g.streak(n, RUN, D0, honest), 'week not met');
      // claiming 3 ticks (or target 2) changes the leaf: not in the tree
      await rejects(g.streak(n, RUN, D0, Array(n).fill([3, 3])), 'week not sealed');
      const lower = [...honest];
      lower[n - 1] = [2, 2];
      await rejects(g.streak(n, RUN, D0, lower), 'week not sealed');
    });
    it('rejects weeks that are not consecutive (shifted first day)', async () => {
      await rejects(h.streak(n, RUN, D0 + 1n, met()), 'week not sealed');
      await rejects(h.streak(n, RUN, D0 - 7n, met()), 'week not sealed');
    });
    it('rejects a week that is not in the tree, even with a forged path', async () => {
      const leaf = RUN.leaf(wk(n), 3, 3); // week n was never sealed
      const real = h.ledger.seals.pathForLeaf(0n, RUN.leaf(wk(0), 3, 3));
      await rejects(
        h.streak(n, RUN, wk(1), [...met().slice(1), [3, 3]], { paths: { [hex(leaf)]: { ...real, leaf } } }),
        'week not sealed',
      );
    });
    it('rejects a late-sealed week (the seal never got in)', async () => {
      const g = await Habits.deploy();
      for (let i = 0; i < n; i++) {
        if (i === 1) {
          g.time = (wk(i) + 7n) * DAY + GRACE + 60n;
          await rejects(g.seal(RUN, wk(i), 3, 3), 'sealed too late');
        } else await g.sealOnTime(RUN, wk(i), 3, 3);
      }
      await rejects(g.streak(n, RUN, D0, Array(n).fill([3, 3])), 'week not sealed');
    });
    it('rejects an unknown root', async () => {
      await rejects(h.streak(n, RUN, D0, met(), { root: { field: 12345n } }), 'unknown seals root');
    });
    it('min_target: a week below the claimed minimum is rejected', async () => {
      await h.streak(n, RUN, D0, met(), { minTarget: 3n });
      await rejects(h.streak(n, RUN, D0, met(), { minTarget: 4n }), 'target below the claimed minimum');
    });
    it('not_before: the latest week must start on or after it', async () => {
      await h.streak(n, RUN, D0, met(), { notBefore: wk(n - 1) });
      await rejects(h.streak(n, RUN, D0, met(), { notBefore: wk(n - 1) + 1n }), 'streak ended too early');
    });
    it('rejects count 0 and count above the maximum', async () => {
      await rejects(h.streak(n, RUN, D0, met(), { count: 0 }), 'bad count');
      await rejects(h.streak(n, RUN, D0, met(), { count: n + 1 }), 'bad count');
    });
    it('rejects target 0 and more than 7 ticks', async () => {
      const g = await Habits.deploy();
      await g.sealOnTime(RUN, wk(0), 0, 0);
      await g.sealOnTime(RUN, wk(1), 9, 3);
      await rejects(g.streak(n, RUN, wk(0), [[0, 0]]), 'target below the claimed minimum');
      await rejects(g.streak(n, RUN, wk(1), [[9, 3]]), 'more than 7 ticks');
    });
  });
}
