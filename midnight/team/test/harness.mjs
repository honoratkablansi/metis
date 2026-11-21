// Runs the compiled team contract (../managed/team) in-process with
// @midnight-ntwrk/compact-runtime: no node, no proofs. Each call gets a fresh
// circuit context carrying the ledger state from the previous successful call
// and an explicit block time (`time`, seconds), which is what blockTimeLt /
// blockTimeGte compare against (QueryContext.block.secondsSinceEpoch).
import * as rt from '@midnight-ntwrk/compact-runtime';
import {
  Contract,
  ledger,
  pureCircuits,
  ProposalKind,
} from '../managed/team/contract/index.js';

export { pureCircuits, ProposalKind };

export const DAY = 86_400n;
export const MIN_INACTIVE = 30n * DAY;
export const MIN_NOTICE = 7n * DAY;
export const SKEW = 3_600n;
export const ZERO = new Uint8Array(32);

// 32 bytes all equal to `n` (n = 1 -> 0x0101…01).
export const bytes = (n) => new Uint8Array(32).fill(n);
export const hex = (b) => Buffer.from(b).toString('hex');

// Reference witness implementation: secrets come from the private state,
// which the caller sets per call ({ lead, next, payer, anon, anonPath }).
// anon_path returns `anonPath` when given (tests pass stale or forged
// paths), else looks the leaf up in the current tree.
export const witnesses = {
  lead_secret: ({ privateState }) => {
    if (!privateState?.lead) throw new Error('no lead secret');
    return [privateState, privateState.lead];
  },
  next_secret: ({ privateState }) => {
    if (!privateState?.next) throw new Error('no next secret');
    return [privateState, privateState.next];
  },
  payer_secret: ({ privateState }) => {
    if (!privateState?.payer) throw new Error('no payer secret');
    return [privateState, privateState.payer];
  },
  anon_secret: ({ privateState }) => {
    if (!privateState?.anon) throw new Error('no anon secret');
    return [privateState, privateState.anon];
  },
  anon_path: ({ privateState, ledger }, leaf) => {
    const path = privateState?.anonPath ?? ledger.anon_tree.findPathForLeaf(leaf);
    if (!path) throw new Error('leaf not in the anonymous member tree');
    return [privateState, path];
  },
};

// The UTC day number of block time t (seconds).
export const dayOf = (t) => BigInt(t) / DAY;

// An anonymous member: one secret; its leaf goes in the contract's tree.
export class AnonMember {
  constructor(tag) {
    this.secret = bytes(0xc0 + tag);
  }
  get leaf() {
    return pureCircuits.anon_leaf(this.secret);
  }
  nullifier(day, k) {
    return pureCircuits.anon_nullifier(this.secret, day, k);
  }
}

// A person with a chain of per-generation secrets: gen(n) is secret n.
export class Person {
  constructor(tag) {
    this.tag = tag;
    this.n = 0;
  }
  gen(n) {
    return bytes((this.tag * 16 + n) & 0xff);
  }
  get secret() {
    return this.gen(this.n);
  }
  get nextSecret() {
    return this.gen(this.n + 1);
  }
  get leadId() {
    return pureCircuits.lead_id(this.secret);
  }
  get memberId() {
    return pureCircuits.member_id(this.secret);
  }
  get nextCommit() {
    return pureCircuits.next_commitment(this.nextSecret);
  }
  get identity() {
    return bytes(0xa0 + this.tag);
  }
}

let nonceCounter = 0;
export const proposal = (kind, fields = {}) => ({
  kind,
  a: fields.a ?? ZERO,
  b: fields.b ?? ZERO,
  c: fields.c ?? ZERO,
  inactive_secs: fields.inactive_secs ?? 0n,
  notice_secs: fields.notice_secs ?? 0n,
  nonce: fields.nonce ?? bytes(++nonceCounter & 0xff),
});

export class Team {
  static async deploy({
    policy = bytes(0x50),
    first,
    payerSecret = bytes(0xee),
    inactive = MIN_INACTIVE,
    notice = MIN_NOTICE,
    anonLimit = 3n,
    time = 1_800_000_000n,
  }) {
    const t = new Team();
    t.contract = new Contract(witnesses);
    t.address = rt.dummyContractAddress();
    t.cpk = '00'.repeat(32);
    t.time = time;
    const res = await t.contract.initialState(
      rt.createConstructorContext({}, t.cpk),
      policy,
      first.leadId,
      first.nextCommit,
      first.identity,
      pureCircuits.payer_id(payerSecret),
      inactive,
      notice,
      anonLimit,
    );
    t.state = res.currentContractState.data; // ChargedState
    return t;
  }

  // Run circuit `name` with private state `ps` at block time `this.time`.
  // State is only replaced on success, as on chain.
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
    return res;
  }

  get ledger() {
    return ledger(this.state);
  }

  // Convenience wrappers; `now` defaults to the current block time.
  propose(person, p, now = this.time) {
    return this.call('propose', { lead: person.secret }, p, now);
  }
  approve(person, p, now = this.time) {
    return this.call('approve', { lead: person.secret }, p, now);
  }
  adopt(p) {
    return this.call('adopt', {}, p);
  }
  checkIn(person, now = this.time) {
    return this.call('check_in', { lead: person.secret }, now);
  }
  // Propose by the first, approve by the rest, adopt.
  async pass(p, [first, ...rest]) {
    await this.propose(first, p);
    for (const l of rest) await this.approve(l, p);
    await this.adopt(p);
  }
  async addLead(person, approvers) {
    await this.pass(
      proposal(ProposalKind.add_lead, {
        a: person.leadId,
        b: person.nextCommit,
        c: person.identity,
      }),
      approvers,
    );
  }

  addAnon(lead, member) {
    return this.call('add_anon_member', { lead: lead.secret }, member.leaf);
  }
  removeAnon(lead, index) {
    return this.call('remove_anon_member', { lead: lead.secret }, BigInt(index));
  }
  // Post event `id` as member `m` today (by block time) with counter k.
  // `extra` overrides the private state (e.g. { anonPath }) or the day.
  anchorAnon(m, id, k, { day = dayOf(this.time), ...extra } = {}) {
    return this.call('anchor_anon', { anon: m.secret, ...extra }, id, day, BigInt(k));
  }

  leadIds() {
    return this.ledger.leads.map(hex);
  }
  isLead(id) {
    return this.leadIds().includes(hex(id));
  }
}
