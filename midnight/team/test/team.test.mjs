// Execution tests for team.compact: `npm test` (node --test).
import { describe, it, beforeEach } from 'node:test';
import assert from 'node:assert/strict';
import {
  Team,
  Person,
  ProposalKind,
  proposal,
  pureCircuits,
  bytes,
  hex,
  DAY,
  MIN_INACTIVE,
  MIN_NOTICE,
  SKEW,
  ZERO,
} from './harness.mjs';

// Every assert failure from the runtime carries the contract's message.
const rejects = (promise, message) =>
  assert.rejects(promise, (e) => {
    assert.match(String(e?.message ?? e), new RegExp(message));
    return true;
  });

const A = new Person(1);
const B = new Person(2);
const C = new Person(3);
const OUTSIDER = new Person(9);
const PAYER = bytes(0xee);

describe('constructor', () => {
  it('accepts the minimum durations', async () => {
    const t = await Team.deploy({ first: A });
    const l = t.ledger;
    assert.equal(l.inactive_secs, MIN_INACTIVE);
    assert.equal(l.notice_secs, MIN_NOTICE);
    assert.equal(hex(l.leads[0]), hex(A.leadId));
    for (let i = 1; i < 7; i++) assert.equal(hex(l.leads[i]), hex(ZERO));
    assert.equal(hex(l.lead_next.lookup(A.leadId)), hex(A.nextCommit));
    assert.equal(hex(l.lead_identity.lookup(A.leadId)), hex(A.identity));
    assert.equal(hex(l.payer), hex(pureCircuits.payer_id(PAYER)));
    assert.equal(hex(l.policy), hex(bytes(0x50)));
    assert.equal(l.epoch, 0n);
  });
  it('refuses inactive_secs below 30 days', async () => {
    await rejects(Team.deploy({ first: A, inactive: MIN_INACTIVE - 1n }), 'inactive_secs below minimum');
  });
  it('refuses notice_secs below 7 days', async () => {
    await rejects(Team.deploy({ first: A, notice: MIN_NOTICE - 1n }), 'notice_secs below minimum');
  });
  it('refuses a zero lead id', async () => {
    const zeroLead = Object.create(A, { leadId: { value: ZERO } });
    await rejects(Team.deploy({ first: zeroLead }), 'zero lead id');
  });
});

describe('now is checked against block time', () => {
  let t;
  beforeEach(async () => {
    t = await Team.deploy({ first: A });
  });
  it('accepts now = block time and now = block time - 3599', async () => {
    await t.checkIn(A, t.time);
    await t.checkIn(A, t.time - SKEW + 1n);
    assert.equal(t.ledger.last_seen.lookup(A.leadId), t.time); // max is kept
  });
  it('refuses now in the future', async () => {
    await rejects(t.checkIn(A, t.time + 1n), 'now is in the future');
  });
  it('refuses now an hour or more old', async () => {
    await rejects(t.checkIn(A, t.time - SKEW), 'now is too old');
  });
});

describe('two-lead set_policy', () => {
  let t, p;
  beforeEach(async () => {
    t = await Team.deploy({ first: A });
    await t.addLead(B, [A]); // one-lead team: A's approval suffices
    p = proposal(ProposalKind.set_policy, {
      a: bytes(0x51),
      b: pureCircuits.payer_id(bytes(0xef)),
      inactive_secs: 90n * DAY,
      notice_secs: 30n * DAY,
    });
  });
  it('one-lead team added B with only A approving', () => {
    assert.ok(t.isLead(B.leadId));
    assert.equal(hex(t.ledger.lead_identity.lookup(B.leadId)), hex(B.identity));
  });
  it('refuses adopt with a missing approval, then adopts when both approved', async () => {
    await t.propose(A, p);
    await rejects(t.adopt(p), 'missing approval');
    await t.approve(B, p);
    await t.adopt(p);
    const l = t.ledger;
    assert.equal(hex(l.policy), hex(bytes(0x51)));
    assert.equal(hex(l.payer), hex(pureCircuits.payer_id(bytes(0xef))));
    assert.equal(l.inactive_secs, 90n * DAY);
    assert.equal(l.notice_secs, 30n * DAY);
    assert.ok(l.adopted.member(pureCircuits.proposal_hash(p)));
  });
  it('refuses re-adopting or re-proposing an adopted proposal', async () => {
    await t.pass(p, [A, B]);
    await rejects(t.adopt(p), 'already adopted');
    await rejects(t.propose(A, p), 'already adopted');
    await rejects(t.approve(B, p), 'already adopted');
  });
  it('refuses adopting an unproposed proposal and approving one', async () => {
    await rejects(t.adopt(p), 'not proposed');
    await rejects(t.approve(B, p), 'not proposed');
  });
  it('refuses durations below the minimums at adoption', async () => {
    const bad = proposal(ProposalKind.set_policy, {
      a: bytes(0x52), b: t.ledger.payer, inactive_secs: MIN_INACTIVE - 1n, notice_secs: MIN_NOTICE,
    });
    await t.propose(A, bad);
    await t.approve(B, bad);
    await rejects(t.adopt(bad), 'inactive_secs below minimum');
    const bad2 = proposal(ProposalKind.set_policy, {
      a: bytes(0x52), b: t.ledger.payer, inactive_secs: MIN_INACTIVE, notice_secs: MIN_NOTICE - 1n,
    });
    await t.propose(A, bad2);
    await t.approve(B, bad2);
    await rejects(t.adopt(bad2), 'notice_secs below minimum');
  });
  it('refuses a non-lead proposing or approving', async () => {
    await rejects(t.propose(OUTSIDER, p), 'not a lead');
    await t.propose(A, p);
    await rejects(t.approve(OUTSIDER, p), 'not a lead');
    // a member secret is not a lead secret either
    await t.call('add_member', { lead: A.secret }, OUTSIDER.memberId, OUTSIDER.nextCommit, OUTSIDER.identity);
    await rejects(t.approve(OUTSIDER, p), 'not a lead');
  });
  it('records approvals as proposal hash -> set of lead ids and updates last_seen', async () => {
    t.time += 100n;
    await t.propose(A, p);
    const h = pureCircuits.proposal_hash(p);
    assert.ok(t.ledger.approvals.member(h));
    assert.ok(t.ledger.approvals.lookup(h).member(A.leadId));
    assert.ok(!t.ledger.approvals.lookup(h).member(B.leadId));
    await t.approve(B, p);
    assert.equal(t.ledger.approvals.lookup(h).size(), 2n);
    assert.equal(t.ledger.last_seen.lookup(A.leadId), t.time);
  });
  it('records an adopted prune request', async () => {
    const pr = proposal(ProposalKind.prune, { a: bytes(0x77) });
    await t.pass(pr, [A, B]);
    assert.ok(t.ledger.prunes.member(bytes(0x77)));
  });
});

describe('add_lead cap and remove_lead', () => {
  it('adds leads up to 7 and refuses an 8th', async () => {
    const t = await Team.deploy({ first: A });
    const people = [A];
    for (let tag = 2; tag <= 7; tag++) {
      const p = new Person(tag);
      await t.addLead(p, people);
      people.push(p);
    }
    assert.equal(t.leadIds().filter((x) => x !== hex(ZERO)).length, 7);
    const eighth = new Person(8);
    const p8 = proposal(ProposalKind.add_lead, { a: eighth.leadId, b: eighth.nextCommit, c: eighth.identity });
    await t.propose(people[0], p8);
    for (const l of people.slice(1)) await t.approve(l, p8);
    await rejects(t.adopt(p8), 'at most 7 leads');
  });
  it('refuses adding an existing lead', async () => {
    const t = await Team.deploy({ first: A });
    const p = proposal(ProposalKind.add_lead, { a: A.leadId, b: A.nextCommit, c: A.identity });
    await t.propose(A, p);
    await rejects(t.adopt(p), 'already a lead');
  });
  it('reuses an emptied slot', async () => {
    const t = await Team.deploy({ first: A });
    await t.addLead(B, [A]);
    await t.addLead(C, [A, B]);
    await t.pass(proposal(ProposalKind.remove_lead, { a: B.leadId }), [A, C]);
    assert.equal(hex(t.ledger.leads[1]), hex(ZERO));
    const D = new Person(4);
    await t.addLead(D, [A, C]);
    assert.equal(hex(t.ledger.leads[1]), hex(D.leadId));
  });

  describe('remove_lead with three leads', () => {
    let t, rm;
    beforeEach(async () => {
      t = await Team.deploy({ first: A });
      await t.addLead(B, [A]);
      await t.addLead(C, [A, B]);
      rm = proposal(ProposalKind.remove_lead, { a: C.leadId });
    });
    it('needs every other lead (not the removed one)', async () => {
      await t.propose(A, rm);
      await rejects(t.adopt(rm), 'missing approval');
      await t.approve(B, rm);
      await t.adopt(rm); // C never approved
      assert.ok(!t.isLead(C.leadId));
      assert.ok(!t.ledger.lead_next.member(C.leadId));
      assert.ok(!t.ledger.lead_identity.member(C.leadId));
      assert.ok(!t.ledger.last_seen.member(C.leadId));
      assert.equal(t.ledger.epoch, 1n);
      await rejects(t.checkIn(C), 'not a lead');
    });
    it("the removed lead's own approval does not replace another's", async () => {
      await t.propose(A, rm);
      await t.approve(C, rm);
      await rejects(t.adopt(rm), 'missing approval');
    });
    it('refuses removing a non-lead', async () => {
      const p2 = proposal(ProposalKind.remove_lead, { a: OUTSIDER.leadId });
      await t.propose(A, p2);
      await t.approve(B, p2);
      await t.approve(C, p2);
      await rejects(t.adopt(p2), 'not a lead');
    });
  });

  it('refuses removing the last lead', async () => {
    const t = await Team.deploy({ first: A });
    const p = proposal(ProposalKind.remove_lead, { a: A.leadId });
    await t.propose(A, p);
    await rejects(t.adopt(p), 'cannot remove the last lead');
  });
});

describe('rotate_lead (pre-rotation)', () => {
  let t, a;
  beforeEach(async () => {
    a = new Person(1);
    t = await Team.deploy({ first: a });
    await t.addLead(B, [a]);
  });
  const rotate = (t, nextSecret, oldId, newId, newNext) =>
    t.call('rotate_lead', { next: nextSecret }, oldId, newId, newNext);

  it('a thief holding only the current secret cannot rotate', async () => {
    const stolen = a.secret;
    await rejects(
      rotate(t, stolen, a.leadId, pureCircuits.lead_id(stolen), pureCircuits.next_commitment(bytes(0x99))),
      'wrong next secret',
    );
    // nor by naming a fresh id of its own
    await rejects(
      rotate(t, stolen, a.leadId, OUTSIDER.leadId, pureCircuits.next_commitment(bytes(0x99))),
      'wrong next secret',
    );
  });
  it('refuses a new id that is not the lead id of the next secret', async () => {
    await rejects(rotate(t, a.nextSecret, a.leadId, OUTSIDER.leadId, ZERO), 'new id does not match secret');
  });
  it('the true next secret rotates; the old id loses its rights', async () => {
    const oldId = a.leadId;
    const oldSecret = a.secret;
    const slot = t.leadIds().indexOf(hex(oldId));
    a.n = 1; // generation 1 becomes current; commit to generation 2
    await rotate(t, a.secret, oldId, a.leadId, a.nextCommit);
    const l = t.ledger;
    assert.equal(hex(l.leads[slot]), hex(a.leadId));
    assert.ok(!t.isLead(oldId));
    assert.equal(hex(l.lead_identity.lookup(a.leadId)), hex(a.identity));
    assert.equal(hex(l.lead_next.lookup(a.leadId)), hex(a.nextCommit));
    assert.ok(!l.lead_next.member(oldId));
    // the thief's stolen generation-0 secret is now useless
    await rejects(t.call('check_in', { lead: oldSecret }, t.time), 'not a lead');
    const p = proposal(ProposalKind.prune, { a: bytes(1) });
    await rejects(t.call('propose', { lead: oldSecret }, p, t.time), 'not a lead');
    // and cannot rotate the new id with generation 1 (already used) either
    await rejects(rotate(t, a.gen(1), a.leadId, a.leadId, ZERO), 'wrong next secret|already a lead');
    // the owner acts with generation 1
    await t.checkIn(a);
    await t.pass(p, [a, B]);
    assert.ok(t.ledger.prunes.member(bytes(1)));
  });
  it('approvals made under the old id do not count for the new id', async () => {
    const p = proposal(ProposalKind.prune, { a: bytes(2) });
    await t.propose(a, p);
    await t.approve(B, p);
    const oldId = a.leadId;
    a.n = 1;
    await rotate(t, a.secret, oldId, a.leadId, a.nextCommit);
    await rejects(t.adopt(p), 'missing approval');
    await t.approve(a, p);
    await t.adopt(p);
  });
});

describe('inactive-lead removal', () => {
  const T0 = 1_800_000_000n;
  let t, rmB;
  beforeEach(async () => {
    t = await Team.deploy({ first: A, time: T0 });
    await t.addLead(B, [A]);
    await t.checkIn(B); // B last seen at T0
    rmB = proposal(ProposalKind.remove_inactive, { a: B.leadId });
    t.time = T0 + MIN_INACTIVE - DAY;
    await t.propose(A, rmB); // only A (the other lead) approves
  });
  it('plain adopt refuses remove_inactive', async () => {
    await rejects(t.adopt(rmB), 'use adopt_inactive_start');
  });
  it('refuses starting too early', async () => {
    await rejects(t.call('adopt_inactive_start', {}, rmB, t.time), 'lead not inactive long enough');
    // exactly inactive_secs is still too early (one hour of skew is added)
    t.time = T0 + MIN_INACTIVE;
    await rejects(t.call('adopt_inactive_start', {}, rmB, t.time), 'lead not inactive long enough');
  });
  it('refuses starting without every other lead approving', async () => {
    const C3 = new Person(3);
    await t.addLead(C3, [A, B]);
    const p = proposal(ProposalKind.remove_inactive, { a: B.leadId });
    await t.propose(A, p);
    t.time = T0 + MIN_INACTIVE + SKEW;
    await rejects(t.call('adopt_inactive_start', {}, p, t.time), 'missing approval');
  });
  it('notice period, then removal when the lead stays silent', async () => {
    const start = T0 + MIN_INACTIVE + SKEW;
    t.time = start;
    await t.call('adopt_inactive_start', {}, rmB, t.time);
    const n = t.ledger.notices.lookup(pureCircuits.proposal_hash(rmB));
    assert.equal(hex(n.target), hex(B.leadId));
    assert.equal(n.target_seen, T0);
    assert.equal(n.deadline, start + SKEW + MIN_NOTICE);
    t.time = start + MIN_NOTICE; // notice_secs passed, but not the skew margin
    await rejects(t.call('adopt_inactive_finish', {}, rmB), 'notice period not over');
    t.time = start + SKEW + MIN_NOTICE;
    await t.call('adopt_inactive_finish', {}, rmB);
    assert.ok(!t.isLead(B.leadId));
    assert.equal(t.ledger.epoch, 1n);
    assert.ok(t.ledger.adopted.member(pureCircuits.proposal_hash(rmB)));
    assert.ok(!t.ledger.notices.member(pureCircuits.proposal_hash(rmB)));
    await rejects(t.call('adopt_inactive_finish', {}, rmB), 'no notice');
  });
  it('a check-in by the target during the notice cancels it', async () => {
    const start = T0 + MIN_INACTIVE + SKEW;
    t.time = start;
    await t.call('adopt_inactive_start', {}, rmB, t.time);
    t.time = start + DAY;
    await t.checkIn(B);
    t.time = start + SKEW + MIN_NOTICE;
    await rejects(t.call('adopt_inactive_finish', {}, rmB), 'lead acted during notice');
    assert.ok(t.isLead(B.leadId));
    // restarting needs a fresh inactive period from the check-in
    await rejects(t.call('adopt_inactive_start', {}, rmB, t.time), 'lead not inactive long enough');
  });
  it('an approval by the target during the notice also cancels it', async () => {
    t.time = T0 + MIN_INACTIVE + SKEW;
    await t.call('adopt_inactive_start', {}, rmB, t.time);
    t.time += DAY;
    const other = proposal(ProposalKind.prune, { a: bytes(3) });
    await t.propose(B, other);
    t.time += MIN_NOTICE + SKEW;
    await rejects(t.call('adopt_inactive_finish', {}, rmB), 'lead acted during notice');
  });
  it('refuses removing the only lead as inactive', async () => {
    const solo = await Team.deploy({ first: A, time: T0 });
    const p = proposal(ProposalKind.remove_inactive, { a: A.leadId });
    await solo.propose(A, p);
    solo.time = T0 + 10n * MIN_INACTIVE;
    await rejects(solo.call('adopt_inactive_start', {}, p, solo.time), 'cannot remove the last lead');
  });
});

describe('anchor_batch', () => {
  let t;
  beforeEach(async () => {
    t = await Team.deploy({ first: A, payerSecret: PAYER });
  });
  it('the payer anchors; duplicates are refused', async () => {
    await t.call('anchor_batch', { payer: PAYER }, bytes(0x31));
    assert.ok(t.ledger.anchors.member(bytes(0x31)));
    await rejects(t.call('anchor_batch', { payer: PAYER }, bytes(0x31)), 'already anchored');
    await t.call('anchor_batch', { payer: PAYER }, bytes(0x32));
    assert.equal(t.ledger.anchors.size(), 2n);
  });
  it('a lead or outsider is not the payer', async () => {
    await rejects(t.call('anchor_batch', { payer: A.secret }, bytes(0x31)), 'not the payer');
    await rejects(t.call('anchor_batch', { payer: OUTSIDER.secret }, bytes(0x31)), 'not the payer');
  });
  it('a policy change of payer moves the right', async () => {
    const np = bytes(0xef);
    await t.pass(proposal(ProposalKind.set_policy, {
      a: t.ledger.policy, b: pureCircuits.payer_id(np), inactive_secs: MIN_INACTIVE, notice_secs: MIN_NOTICE,
    }), [A]);
    await rejects(t.call('anchor_batch', { payer: PAYER }, bytes(0x33)), 'not the payer');
    await t.call('anchor_batch', { payer: np }, bytes(0x33));
  });
});

describe('members', () => {
  let t, m;
  beforeEach(async () => {
    t = await Team.deploy({ first: A });
    m = new Person(5);
  });
  const add = (who, p) => t.call('add_member', { lead: who.secret }, p.memberId, p.nextCommit, p.identity);
  it('any lead adds and removes; removal bumps the epoch', async () => {
    await add(A, m);
    assert.equal(hex(t.ledger.members.lookup(m.memberId)), hex(m.nextCommit));
    assert.equal(hex(t.ledger.member_identity.lookup(m.memberId)), hex(m.identity));
    await rejects(add(A, m), 'already a member');
    await t.call('remove_member', { lead: A.secret }, m.memberId);
    assert.ok(!t.ledger.members.member(m.memberId));
    assert.ok(!t.ledger.member_identity.member(m.memberId));
    assert.equal(t.ledger.epoch, 1n);
    await rejects(t.call('remove_member', { lead: A.secret }, m.memberId), 'not a member');
  });
  it('a non-lead cannot add or remove', async () => {
    await rejects(add(OUTSIDER, m), 'not a lead');
    await add(A, m);
    await rejects(t.call('remove_member', { lead: OUTSIDER.secret }, m.memberId), 'not a lead');
    // a member's own secret is not a lead secret
    await rejects(t.call('remove_member', { lead: m.secret }, m.memberId), 'not a lead');
  });
  it('rotate_member: next secret works, current (stolen) secret does not', async () => {
    await add(A, m);
    await rejects(
      t.call('rotate_member', { next: m.secret }, m.memberId, m.memberId, ZERO),
      'wrong next secret',
    );
    const oldId = m.memberId;
    m.n = 1;
    await rejects(
      t.call('rotate_member', { next: m.secret }, oldId, OUTSIDER.memberId, m.nextCommit),
      'new id does not match secret',
    );
    await t.call('rotate_member', { next: m.secret }, oldId, m.memberId, m.nextCommit);
    assert.ok(!t.ledger.members.member(oldId));
    assert.equal(hex(t.ledger.members.lookup(m.memberId)), hex(m.nextCommit));
    assert.equal(hex(t.ledger.member_identity.lookup(m.memberId)), hex(m.identity));
    assert.equal(t.ledger.epoch, 0n); // rotation is not a removal
  });
});
