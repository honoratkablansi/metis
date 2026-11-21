// Fixtures for the Rust side of the team contract (src/team/fixtures/,
// `npm run fixtures`). Runs one long, deterministic scenario through the
// compiled contract with the reference harness and writes, for every call:
// the circuit, its arguments and witness secrets, the block time, the
// contract state before and after (serialized `ContractState`, as an indexer
// returns it) and the call's proof preimage (inputs, transcripts) as
// `proofDataIntoSerializedPreimage` builds it. Rust checks its own programs
// against all of it (src/team/program.rs tests).
//
//   node test/fixtures.mjs [out.json]   (default ../../src/team/fixtures/team_steps.json)
import { writeFileSync } from 'node:fs';
import { fileURLToPath } from 'node:url';
import * as rt from '@midnight-ntwrk/compact-runtime';
import * as ocrt from '@midnightntwrk/onchain-runtime-v4';
import {
  Team,
  Person,
  ProposalKind,
  proposal,
  pureCircuits,
  bytes,
  hex,
  DAY,
  SKEW,
} from './harness.mjs';

const out =
  process.argv[2] ??
  fileURLToPath(new URL('../../../src/team/fixtures/team_steps.json', import.meta.url));

const T0 = 1_800_000_000n;
const PAYER = bytes(0xee);
const PAYER2 = bytes(0xef);

const A = new Person(1);
const B = new Person(2);
const C = new Person(3);
const D = new Person(4);
const E = new Person(5);
const F = new Person(6);
const G = new Person(7);
const H = new Person(8);
const I = new Person(10);
const M = new Person(11);
const M2 = new Person(12);

const stateHex = (t) => {
  const cs = t.contractState;
  cs.data = new rt.ChargedState(t.state.state);
  return Buffer.from(cs.serialize()).toString('hex');
};

const jsonArg = (v) => {
  if (v instanceof Uint8Array) return hex(v);
  if (typeof v === 'bigint') return v.toString();
  if (typeof v === 'object') {
    return Object.fromEntries(Object.entries(v).map(([k, x]) => [k, jsonArg(x)]));
  }
  return v;
};

const states = [];
const steps = [];

const t = await Team.deploy({ first: A, payerSecret: PAYER, time: T0 });
// Keep the deploy's ContractState (operations included) to serialize states.
t.contractState = (
  await t.contract.initialState(
    rt.createConstructorContext({}, t.cpk),
    bytes(0x50),
    A.leadId,
    A.nextCommit,
    A.identity,
    pureCircuits.payer_id(PAYER),
    30n * DAY,
    7n * DAY,
  )
).currentContractState;
const constructor = {
  policy: hex(bytes(0x50)),
  first_lead: hex(A.leadId),
  first_next: hex(A.nextCommit),
  first_identity: hex(A.identity),
  payer: hex(pureCircuits.payer_id(PAYER)),
  inactive: (30n * DAY).toString(),
  notice: (7n * DAY).toString(),
};
states.push(stateHex(t));

// One call: run it, record everything.
async function step(name, circuit, witness, ...args) {
  const before = states.length - 1;
  const res = await t.call(circuit, { ...witness }, ...args);
  const trace = res.context.callProofDataTrace;
  const pd = trace[trace.length - 1];
  const preimage = ocrt.proofDataIntoSerializedPreimage(
    pd.input,
    pd.output,
    pd.publicTranscript,
    pd.privateTranscriptOutputs,
    circuit,
  );
  states.push(stateHex(t));
  steps.push({
    name,
    circuit,
    witness: jsonArg(witness),
    args: args.map(jsonArg),
    time: t.time.toString(),
    before,
    after: states.length - 1,
    preimage: Buffer.from(preimage).toString('hex'),
  });
}

const now = () => t.time;
const propose = (name, who, p) => step(name, 'propose', { lead: who.secret }, p, now());
const approve = (name, who, p) => step(name, 'approve', { lead: who.secret }, p, now());
const adopt = (name, p) => step(name, 'adopt', {}, p);
async function pass(label, p, [first, ...rest]) {
  await propose(`${label}: propose`, first, p);
  for (const [i, l] of rest.entries()) await approve(`${label}: approve ${i + 2}/${rest.length + 1}`, l, p);
  await adopt(`${label}: adopt`, p);
}
const addLead = (label, person, approvers) =>
  pass(
    label,
    proposal(ProposalKind.add_lead, { a: person.leadId, b: person.nextCommit, c: person.identity }),
    approvers,
  );

// `now` an hour old minus a bit, so the block time differs from it.
t.time = T0 + 10n;
await step('check_in A', 'check_in', { lead: A.secret }, T0);
t.time += 60n;
await addLead('add_lead B (1 lead)', B, [A]);
t.time += 60n;
await addLead('add_lead C (2 leads)', C, [A, B]);
t.time += 60n;
const policy = proposal(ProposalKind.set_policy, {
  a: bytes(0x51),
  b: pureCircuits.payer_id(PAYER2),
  inactive_secs: 90n * DAY,
  notice_secs: 30n * DAY,
});
await pass('set_policy (3 leads)', policy, [A, B, C]);
t.time += 60n;
{
  // Proposing an already proposed change counts as approving it (the
  // approvals set exists already: propose's other branch).
  const prune = proposal(ProposalKind.prune, { a: bytes(0x61) });
  await propose('prune: propose', B, prune);
  await propose('prune: propose again', C, prune);
  await approve('prune: approve 3/3', A, prune);
  await adopt('prune: adopt', prune);
}
t.time += 60n;
await step('add_member M by B', 'add_member', { lead: B.secret }, M.memberId, M.nextCommit, M.identity);
{
  const old = M.memberId;
  const s = M.nextSecret;
  M.n += 1;
  await step('rotate_member M', 'rotate_member', { next: s }, old, M.memberId, M.nextCommit);
}
await step('add_member M2 by A', 'add_member', { lead: A.secret }, M2.memberId, M2.nextCommit, M2.identity);
await step('remove_member M2 by C', 'remove_member', { lead: C.secret }, M2.memberId);
await step('anchor_batch by the new payer', 'anchor_batch', { payer: PAYER2 }, bytes(0x77));
{
  const old = C.leadId;
  const s = C.nextSecret;
  C.n += 1;
  await step('rotate_lead C', 'rotate_lead', { next: s }, old, C.leadId, C.nextCommit);
}
t.time += 60n;
await pass('remove_lead C', proposal(ProposalKind.remove_lead, { a: C.leadId }), [A, B]);
t.time += 60n;
await addLead('add_lead D (2 leads, reuses a slot)', D, [B, A]);
t.time += 60n;
const rmB = proposal(ProposalKind.remove_inactive, { a: B.leadId });
await propose('remove_inactive B: propose', A, rmB);
await approve('remove_inactive B: approve', D, rmB);
// B was last seen at most a few minutes after T0; 90 days of policy.
t.time = T0 + 91n * DAY;
await step('adopt_inactive_start B', 'adopt_inactive_start', {}, rmB, now() - 100n);
t.time += DAY;
await step('check_in A during the notice', 'check_in', { lead: A.secret }, now());
t.time += 30n * DAY + SKEW;
await step('adopt_inactive_finish B', 'adopt_inactive_finish', {}, rmB);
t.time += 60n;
await addLead('add_lead E', E, [A, D]);
await addLead('add_lead F', F, [D, E, A]);
await addLead('add_lead G', G, [A, D, E, F]);
await addLead('add_lead H', H, [A, D, E, F, G]);
await addLead('add_lead I (6 leads)', I, [H, A, D, E, F, G]);

writeFileSync(out, JSON.stringify({ T0: T0.toString(), constructor, states, steps }, null, 1) + '\n');
console.log(`wrote ${steps.length} steps, ${states.length} states to ${out}`);
