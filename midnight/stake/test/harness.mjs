// Runs the compiled habit stake contract (../managed/habit_stake) in-process
// with @midnight-ntwrk/compact-runtime: no node. Each call gets a fresh
// circuit context carrying the ledger state of the previous successful call
// and an explicit block time (`time`, seconds), which blockTimeLt /
// blockTimeGte compare against.
//
// compact-runtime runs the circuit and records its token effects
// (effects.unshieldedInputs / unshieldedOutputs / claimedUnshieldedSpends)
// but enforces none of them: it holds no contract balance and builds no
// transaction. `Ledger` below mirrors what the ledger does with those
// effects (midnight-ledger-v9 1.0.2, see FINDINGS.md §4):
//   - the transaction balance per token type (verify.rs `balance`,
//     `balancing_check`): offer inputs + contract outputs
//     - offer outputs - contract inputs must not be negative;
//   - every claimed unshielded spend to a user must be a real UTXO output of
//     the same intent (verify.rs `effects_check`, claimed ⊆ real);
//   - the contract's balance after the call (semantics.rs: checked add of
//     inputs, checked sub of outputs).
// It is a model of those rules, not the ledger itself.
import * as rt from '@midnight-ntwrk/compact-runtime';
import {
  Contract,
  ledger,
  pureCircuits,
  SettleMode,
  Forfeit,
  Outcome,
} from '../managed/habit_stake/contract/index.js';

export { pureCircuits, SettleMode, Forfeit, Outcome, ledger };

export const HOUR = 3_600n;
export const DAY = 86_400n;
export const WEEK = 7n * DAY;
export const GRACE = 2n * DAY; // the client's default
export const ZERO = new Uint8Array(32);
export const NIGHT_HEX = '00'.repeat(32); // nativeToken()

export const bytes = (n) => new Uint8Array(32).fill(n);
export const hex = (b) => Buffer.from(b).toString('hex');
export const userAddr = (n) => ({ bytes: bytes(n) });

// Reference witness: the referee secret comes from the private state.
export const witnesses = {
  referee_secret: ({ privateState }) => {
    if (!privateState?.referee) throw new Error('no referee secret');
    return [privateState, privateState.referee];
  },
};

const isNight = (tt) => tt.tag === 'unshielded' && tt.raw === NIGHT_HEX;

// The NIGHT parts of a call's effects, as plain numbers and lists.
export function nightEffects(effects) {
  let into = 0n; // contract receives (unshieldedInputs)
  let out = 0n; // contract sends (unshieldedOutputs)
  const claims = []; // claimed UTXO outputs: { to: {tag, address}, value }
  for (const [tt, v] of effects.unshieldedInputs) {
    if (!isNight(tt)) throw new Error(`unexpected input token ${JSON.stringify(tt)}`);
    into += v;
  }
  for (const [tt, v] of effects.unshieldedOutputs) {
    if (!isNight(tt)) throw new Error(`unexpected output token ${JSON.stringify(tt)}`);
    out += v;
  }
  for (const [[tt, addr], v] of effects.claimedUnshieldedSpends) {
    if (!isNight(tt)) throw new Error(`unexpected claimed token ${JSON.stringify(tt)}`);
    claims.push({ to: addr, value: v });
  }
  for (const k of ['shieldedMints', 'unshieldedMints']) {
    if (effects[k].size) throw new Error(`unexpected ${k}`);
  }
  return { into, out, claims };
}

// The unshielded offer a wallet would add for these effects: NIGHT inputs
// worth what the contract takes in (net), and one UTXO output per claimed
// spend. `funding` is the value of the wallet UTXOs spent (change goes back
// to `changeTo`).
export function offerFor(ne, { funding = ne.into, changeTo = 'ff'.repeat(32) } = {}) {
  const inputs = ne.into > 0n ? [{ value: funding, type: NIGHT_HEX }] : [];
  const outputs = ne.claims.map((c) => ({ value: c.value, owner: c.to.address, type: NIGHT_HEX }));
  if (ne.into > 0n && funding > ne.into) outputs.push({ value: funding - ne.into, owner: changeTo, type: NIGHT_HEX });
  return { inputs, outputs };
}

// Ledger checks of one call + offer (model, see the header).
export function checkTx(ne, offer) {
  const sum = (xs) => xs.reduce((a, x) => a + x.value, 0n);
  const bal = sum(offer.inputs) + ne.out - sum(offer.outputs) - ne.into;
  if (bal < 0n) throw new Error(`BalanceCheckOverspend: NIGHT ${bal}`);
  if (offer.outputs.some((o) => o.value === 0n)) throw new Error('ZeroValueUtxo');
  const real = offer.outputs.map((o) => `${o.owner}:${o.value}`);
  for (const c of ne.claims) {
    if (c.to.tag !== 'user') throw new Error('claimed spend to a contract (needs its receiveUnshielded)');
    const i = real.indexOf(`${c.to.address}:${c.value}`);
    if (i < 0) throw new Error('RealUnshieldedSpendsSubsetCheckFailure');
    real.splice(i, 1);
  }
  return bal; // surplus (0 when exact): the ledger does not reject it
}

export class StakeContract {
  static async deploy({ time = 1_800_000_000n } = {}) {
    const c = new StakeContract();
    c.contract = new Contract(witnesses);
    c.address = rt.dummyContractAddress();
    c.cpk = '00'.repeat(32);
    c.time = time;
    c.balance = 0n; // the contract's NIGHT balance, as the ledger keeps it
    c.paid = []; // every UTXO output made: { to, value, circuit }
    c.proofs = []; // { circuit, pd } of every successful call
    const res = await c.contract.initialState(rt.createConstructorContext({}, c.cpk));
    c.state = res.currentContractState.data; // ChargedState
    return c;
  }

  // Run circuit `name` with private state `ps` at block time `this.time`.
  // State and balance change only on success, as on chain.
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
    const qc = res.context.callContext.currentQueryContext;
    const ne = nightEffects(qc.effects);
    const offer = offerFor(ne);
    checkTx(ne, offer);
    const next = this.balance + ne.into - ne.out;
    if (next < 0n) throw new Error('contract BalanceCheckOutOfBounds');
    this.balance = next;
    for (const c of ne.claims) this.paid.push({ to: c.to.address, value: c.value, circuit: name });
    this.state = qc.state;
    this.proofs.push({ circuit: name, pd: res.context.callProofDataTrace.at(-1) });
    return { res, ne, offer };
  }

  get ledger() {
    return ledger(this.state);
  }

  stake(p) {
    return this.call('stake', {}, p.id, p.staker, p.referee, p.mode, p.forfeit, p.forfeitTo, p.perWeek, p.start, BigInt(p.weeks), p.grace);
  }
  settle(refereeSecret, id, k, met) {
    return this.call('settle', { referee: refereeSecret }, id, BigInt(k), met);
  }
  expire(id, k) {
    return this.call('expire', {}, id, BigInt(k));
  }

  outcome(id, k) {
    const m = this.ledger.outcomes.lookup(id);
    return m.member(BigInt(k)) ? m.lookup(BigInt(k)) : undefined;
  }
  // Week k's end and grace end for stake p.
  static weekEnd(p, k) {
    return p.start + (BigInt(k) + 1n) * WEEK;
  }
  static graceEnd(p, k) {
    return StakeContract.weekEnd(p, k) + p.grace;
  }
}

// A default stake starting at block time t (week 0 starts now).
let idCounter = 0;
export function stakeParams(t, overrides = {}) {
  return {
    id: bytes(0x10 + (++idCounter % 0xe0)),
    staker: userAddr(0xa1),
    referee: pureCircuits.referee_id(bytes(0xbb)),
    mode: SettleMode.referee,
    forfeit: Forfeit.address,
    forfeitTo: userAddr(0xc1),
    perWeek: 1_000_000n, // 1 NIGHT = 10^6 STAR
    start: t,
    weeks: 4,
    grace: GRACE,
    ...overrides,
  };
}
export const REFEREE = bytes(0xbb);
