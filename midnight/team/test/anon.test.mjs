// Execution tests for team.compact's anonymous mode (docs/TEAMS.md §4.3):
// `npm test` (node --test).
import { describe, it, beforeEach } from 'node:test';
import assert from 'node:assert/strict';
import {
  Team,
  Person,
  AnonMember,
  ProposalKind,
  proposal,
  pureCircuits,
  bytes,
  hex,
  dayOf,
  DAY,
} from './harness.mjs';

const rejects = (promise, message) =>
  assert.rejects(promise, (e) => {
    assert.match(String(e?.message ?? e), new RegExp(message));
    return true;
  });

const A = new Person(1);
const B = new Person(2);
const OUTSIDER = new Person(9);
const M1 = new AnonMember(1);
const M2 = new AnonMember(2);
const M3 = new AnonMember(3);
const NON_MEMBER = new AnonMember(9);

// Every exported ledger field, as comparable JSON.
const toJson = (v) =>
  JSON.stringify(v, (_, x) =>
    x instanceof Uint8Array ? hex(x) : typeof x === 'bigint' ? x.toString() : x,
  );
function snapshot(t) {
  const l = t.ledger;
  const out = {};
  for (const k of Object.keys(Object.getOwnPropertyDescriptors(Object.getPrototypeOf(l))).concat(Object.keys(l))) {
    if (k === 'constructor') continue;
    const v = l[k];
    if (k === 'anon_tree') {
      out[k] = toJson({ root: v.root(), firstFree: v.firstFree(), history: [...v.history()] });
    } else if (v && typeof v === 'object' && !(v instanceof Uint8Array) && typeof v[Symbol.iterator] === 'function' && !Array.isArray(v)) {
      out[k] = toJson([...v]);
    } else {
      out[k] = toJson(v);
    }
  }
  return out;
}
const changedFields = (a, b) => Object.keys(b).filter((k) => a[k] !== b[k]);

describe('anonymous mode: layout and constructor', () => {
  it('anon fields start empty; limit comes from the constructor', async () => {
    const t = await Team.deploy({ first: A, anonLimit: 4n });
    const l = t.ledger;
    assert.equal(l.anon_limit, 4n);
    assert.equal(l.anon_limit_seq, 0n);
    assert.equal(l.anon_size, 0n);
    assert.equal(l.anon_tree.firstFree(), 0n);
    assert.ok(l.anon_nullifiers.isEmpty());
    assert.ok(l.anon_anchors.isEmpty());
  });
  it('state is [[policy], [leads .. epoch], [anon_tree .. anon_limit_seq, 9 reserved]]', async () => {
    const t = await Team.deploy({ first: A });
    const groups = t.state.state.asArray();
    assert.deepEqual(groups.map((g) => g.asArray().length), [1, 15, 15]);
  });
});

describe('anonymous members: add and remove', () => {
  let t;
  beforeEach(async () => {
    t = await Team.deploy({ first: A });
    await t.addLead(B, [A]);
  });
  it('any single lead adds; slots count up', async () => {
    await t.addAnon(A, M1);
    await t.addAnon(B, M2);
    assert.equal(t.ledger.anon_size, 2n);
    assert.equal(t.ledger.anon_tree.findPathForLeaf(M1.leaf).leaf.length, 32);
    assert.ok(t.ledger.anon_tree.findPathForLeaf(M2.leaf));
  });
  it('a non-lead cannot add or remove; zero leaf refused', async () => {
    await rejects(t.addAnon(OUTSIDER, M1), 'not a lead');
    await rejects(t.call('add_anon_member', { lead: A.secret }, new Uint8Array(32)), 'zero leaf');
    await t.addAnon(A, M1);
    await rejects(t.removeAnon(OUTSIDER, 0), 'not a lead');
    // an anonymous member's secret is not a lead secret
    await rejects(t.call('remove_anon_member', { lead: M1.secret }, 0n), 'not a lead');
  });
  it('removal overwrites the slot, clears history and bumps the epoch', async () => {
    await t.addAnon(A, M1);
    await t.addAnon(A, M2);
    await t.addAnon(A, M3);
    assert.equal([...t.ledger.anon_tree.history()].length >= 2, true);
    await t.removeAnon(B, 1);
    const l = t.ledger;
    assert.equal(l.anon_tree.findPathForLeaf(M2.leaf), undefined);
    assert.ok(l.anon_tree.findPathForLeaf(M1.leaf));
    assert.ok(l.anon_tree.findPathForLeaf(M3.leaf));
    assert.deepEqual([...l.anon_tree.history()].map(toJson), [toJson(l.anon_tree.root())]);
    assert.equal(l.anon_size, 3n); // slots are never reused
    assert.equal(l.epoch, 1n);
    await rejects(t.removeAnon(A, 3), 'no such slot');
  });
});

describe('anchor_anon', () => {
  let t, day;
  beforeEach(async () => {
    t = await Team.deploy({ first: A, anonLimit: 2n });
    await t.addAnon(A, M1);
    await t.addAnon(A, M2);
    day = dayOf(t.time);
  });

  it('a member posts; the event id and nullifier are recorded', async () => {
    await t.anchorAnon(M1, bytes(0x71), 0);
    assert.ok(t.ledger.anon_anchors.member(bytes(0x71)));
    assert.ok(t.ledger.anon_nullifiers.member(M1.nullifier(day, 0n)));
    assert.equal(t.ledger.anon_nullifiers.size(), 1n);
  });

  it('the same (day, k) twice is refused; another k or day is fine', async () => {
    await t.anchorAnon(M1, bytes(0x71), 0);
    await rejects(t.anchorAnon(M1, bytes(0x72), 0), 'already posted with this k today');
    await t.anchorAnon(M1, bytes(0x72), 1);
    // M2's k = 0 is its own
    await t.anchorAnon(M2, bytes(0x73), 0);
    t.time += DAY;
    await t.anchorAnon(M1, bytes(0x74), 0);
    assert.equal(t.ledger.anon_anchors.size(), 4n);
  });

  it('k >= daily limit is refused', async () => {
    await rejects(t.anchorAnon(M1, bytes(0x71), 2), 'daily limit reached');
    await rejects(t.anchorAnon(M1, bytes(0x71), 255), 'daily limit reached');
  });

  it('limit 0 turns anonymous posting off', async () => {
    const off = await Team.deploy({ first: A, anonLimit: 0n });
    await off.addAnon(A, M1);
    await rejects(off.anchorAnon(M1, bytes(0x71), 0), 'daily limit reached');
  });

  it('day must be today by block time', async () => {
    await rejects(t.anchorAnon(M1, bytes(0x71), 0, { day: day + 1n }), 'day is in the future');
    await rejects(t.anchorAnon(M1, bytes(0x71), 0, { day: day - 1n }), 'day is over');
    // the first and last second of the day both count as today
    t.time = day * DAY;
    await t.anchorAnon(M1, bytes(0x71), 0);
    t.time = (day + 1n) * DAY - 1n;
    await t.anchorAnon(M1, bytes(0x72), 1);
    t.time += 1n;
    await rejects(t.anchorAnon(M1, bytes(0x73), 0, { day }), 'day is over');
  });

  it('an event id is anchored once', async () => {
    await t.anchorAnon(M1, bytes(0x71), 0);
    await rejects(t.anchorAnon(M2, bytes(0x71), 0), 'already anchored');
  });

  it('a non-member is refused, with a forged path or a real member path', async () => {
    // a path for the non-member's leaf at slot 0 (where M1 is)
    const forged = t.ledger.anon_tree.pathForLeaf(0n, NON_MEMBER.leaf);
    await rejects(t.anchorAnon(NON_MEMBER, bytes(0x71), 0, { anonPath: forged }), 'not an anonymous member');
    // M1's valid path with the non-member's secret: the circuit uses the
    // leaf of its own secret, not the path's leaf
    const m1Path = t.ledger.anon_tree.findPathForLeaf(M1.leaf);
    await rejects(t.anchorAnon(NON_MEMBER, bytes(0x71), 0, { anonPath: m1Path }), 'not an anonymous member');
    // a lead's secret makes no member either
    await rejects(t.call('anchor_anon', { anon: A.secret, anonPath: m1Path }, bytes(0x71), day, 0n), 'not an anonymous member');
  });

  it('proofs against an older root stay valid across additions', async () => {
    const stale = t.ledger.anon_tree.findPathForLeaf(M1.leaf);
    await t.addAnon(A, M3);
    await t.anchorAnon(M1, bytes(0x71), 0, { anonPath: stale });
    await t.anchorAnon(M3, bytes(0x72), 0);
  });

  it('a removed member is refused: stale path, fresh path, or re-added', async () => {
    const stale = t.ledger.anon_tree.findPathForLeaf(M2.leaf);
    await t.anchorAnon(M2, bytes(0x70), 0); // uses k = 0 today
    await t.removeAnon(A, 1);
    // its pre-removal path: the root it leads to is no longer accepted
    await rejects(t.anchorAnon(M2, bytes(0x71), 1, { anonPath: stale }), 'not an anonymous member');
    // a path for its leaf at its old slot in the current tree
    const fresh = t.ledger.anon_tree.pathForLeaf(1n, M2.leaf);
    await rejects(t.anchorAnon(M2, bytes(0x71), 1, { anonPath: fresh }), 'not an anonymous member');
    // the witness can't find it at all
    await rejects(t.anchorAnon(M2, bytes(0x71), 1), 'leaf not in the anonymous member tree');
    // remaining members must use a path against the new root
    await t.anchorAnon(M1, bytes(0x72), 0, { anonPath: t.ledger.anon_tree.pathForLeaf(0n, M1.leaf) });
    // re-adding the same secret keeps its nullifiers spent (no quota reset)
    await t.addAnon(A, M2);
    await rejects(t.anchorAnon(M2, bytes(0x73), 0), 'already posted with this k today');
    await t.anchorAnon(M2, bytes(0x73), 1);
  });

  it('other members proving against a pre-removal root must refresh their path', async () => {
    const m1Old = t.ledger.anon_tree.findPathForLeaf(M1.leaf);
    await t.removeAnon(A, 1);
    await rejects(t.anchorAnon(M1, bytes(0x71), 0, { anonPath: m1Old }), 'not an anonymous member');
    await t.anchorAnon(M1, bytes(0x71), 0);
  });

  it('anchoring changes only the nullifier and event-id sets, and reveals no leaf', async () => {
    await t.addAnon(A, M3);
    const before = snapshot(t);
    const res = await t.anchorAnon(M2, bytes(0x71), 1);
    const after = snapshot(t);
    assert.deepEqual(changedFields(before, after).sort(), ['anon_anchors', 'anon_nullifiers']);
    assert.deepEqual(JSON.parse(after.anon_anchors), [hex(bytes(0x71))]);
    assert.deepEqual(JSON.parse(after.anon_nullifiers), [hex(M2.nullifier(day, 1n))]);

    // The public transcript holds neither the secret, the leaf, nor the
    // leaf's tree hash; k is not disclosed either.
    const pd = res.context.callProofDataTrace.at(-1);
    const pub = toJson(pd.publicTranscript);
    for (const m of [M1, M2, M3]) {
      assert.ok(!pub.includes(hex(m.secret)));
      assert.ok(!pub.includes(hex(m.leaf)));
    }
    assert.ok(pub.includes(hex(bytes(0x71))));
    assert.ok(pub.includes(hex(M2.nullifier(day, 1n))));

    // Posts by different members (and different slots/k) give public
    // transcripts of the same shape: they differ only in event id and
    // nullifier.
    const res2 = await t.anchorAnon(M3, bytes(0x72), 0);
    const pub2 = toJson(res2.context.callProofDataTrace.at(-1).publicTranscript);
    const mask = (s, ...vals) => vals.reduce((x, v) => x.split(hex(v)).join('<v>'), s);
    assert.equal(
      mask(pub, bytes(0x71), M2.nullifier(day, 1n)),
      mask(pub2, bytes(0x72), M3.nullifier(day, 0n)),
    );
  });
});

describe('set_anon_limit (governed)', () => {
  let t;
  beforeEach(async () => {
    t = await Team.deploy({ first: A, anonLimit: 1n });
    await t.addLead(B, [A]);
    await t.addAnon(A, M1);
  });
  const adoptChange = (limit, seq) =>
    t.pass(proposal(ProposalKind.prune, { a: pureCircuits.anon_limit_request(limit, seq) }), [A, B]);

  it('applies a change every lead adopted; anyone may apply it', async () => {
    await rejects(t.anchorAnon(M1, bytes(0x71), 1), 'daily limit reached');
    await adoptChange(3n, 1n);
    await t.call('set_anon_limit', {}, 3n, 1n);
    assert.equal(t.ledger.anon_limit, 3n);
    assert.equal(t.ledger.anon_limit_seq, 1n);
    await t.anchorAnon(M1, bytes(0x71), 2);
  });
  it('refuses a change not adopted (or only proposed)', async () => {
    await rejects(t.call('set_anon_limit', {}, 3n, 1n), 'change not adopted');
    await t.propose(A, proposal(ProposalKind.prune, { a: pureCircuits.anon_limit_request(3n, 1n) }));
    await rejects(t.call('set_anon_limit', {}, 3n, 1n), 'change not adopted');
  });
  it('refuses replays and older changes', async () => {
    await adoptChange(5n, 1n);
    await adoptChange(2n, 2n);
    await t.call('set_anon_limit', {}, 2n, 2n);
    await rejects(t.call('set_anon_limit', {}, 5n, 1n), 'stale change');
    await rejects(t.call('set_anon_limit', {}, 2n, 2n), 'stale change');
    assert.equal(t.ledger.anon_limit, 2n);
  });
});

describe('pure helpers', () => {
  it('leaf and nullifier are domain separated and input sensitive', () => {
    const s = bytes(0x01);
    const leaf = pureCircuits.anon_leaf(s);
    assert.notEqual(hex(leaf), hex(pureCircuits.member_id(s)));
    assert.notEqual(hex(leaf), hex(pureCircuits.lead_id(s)));
    const n = pureCircuits.anon_nullifier(s, 20833n, 0n);
    assert.notEqual(hex(n), hex(pureCircuits.anon_nullifier(s, 20833n, 1n)));
    assert.notEqual(hex(n), hex(pureCircuits.anon_nullifier(s, 20834n, 0n)));
    assert.notEqual(hex(n), hex(pureCircuits.anon_nullifier(bytes(0x02), 20833n, 0n)));
  });
});
