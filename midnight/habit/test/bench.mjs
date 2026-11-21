// H6 spike benchmark: `npm run bench` (needs a proof server; default
// http://127.0.0.1:16300, override with PROOF_SERVER_URL).
// HABIT_VARIANT=habit_poseidon benchmarks the Poseidon-leaf variant.
//
// For each circuit call it runs the circuit in-process, turns the call's
// proof data into a serialized preimage, then
//   1. reports k (circuit size 2^k rows) and key sizes,
//   2. checks the preimage against the ZKIR locally (@midnightntwrk/zkir-v3),
//   3. proves it RUNS times on the proof server (/prove, with the prover key
//      sent along, as midnight-js' httpClientProvingProvider does) and
//      reports wall time per proof and the proof size,
//   (LOCAL_PROVE=1: also proves once in-process with the zkir-v3 WASM prover)
//   4. tampers with one private (witness) output and confirms both the local
//      check and the proof server refuse it.
import { readFileSync, statSync } from 'node:fs';
import { createProvingPayload } from '@midnightntwrk/ledger-v9';
import * as zkir from '@midnightntwrk/zkir-v3';
import { Habits, Habit, rt, dayOf, bytes, VARIANT } from './harness.mjs';

const URL_ = process.env.PROOF_SERVER_URL ?? 'http://127.0.0.1:16300';
const RUNS = Number(process.env.RUNS ?? 3);
const keys = new URL(`../managed/${VARIANT}/keys/`, import.meta.url);
const zk = new URL(`../managed/${VARIANT}/zkir/`, import.meta.url);

const material = (name) => ({
  proverKey: readFileSync(new URL(`${name}.prover`, keys)),
  verifierKey: readFileSync(new URL(`${name}.verifier`, keys)),
  ir: readFileSync(new URL(`${name}.bzkir`, zk)),
});
const PARAMS = process.env.MIDNIGHT_PP ?? `${process.env.HOME}/.cache/midnight/zk-params`;
const provider = (name) => ({
  lookupKey: async () => material(name),
  getParams: async (k) => readFileSync(`${PARAMS}/bls_midnight_2p${k}`),
});

// tamper = [output index, atom index, new bytes]: replace one atom of one
// private (witness) output before building the preimage.
const preimageOf = (res, name, tamper) => {
  const pd = res.context.callProofDataTrace.at(-1);
  let priv = pd.privateTranscriptOutputs;
  if (tamper) {
    const [oi, ai, b] = tamper;
    priv = priv.map((o, i) => (i !== oi ? o : { ...o, value: o.value.map((v, j) => (j === ai ? b : v)) }));
  }
  return rt.proofDataIntoSerializedPreimage(pd.input, pd.output, pd.publicTranscript, priv, name);
};

async function prove(name, preimage) {
  const body = createProvingPayload(preimage, undefined, material(name));
  const t = performance.now();
  const r = await fetch(`${URL_}/prove`, { method: 'POST', body, headers: { 'content-type': 'application/octet-stream', connection: 'close' } });
  const bytes_ = new Uint8Array(await r.arrayBuffer());
  return { ok: r.ok, status: r.status, ms: performance.now() - t, size: bytes_.length, text: r.ok ? '' : Buffer.from(bytes_).toString().slice(0, 160) };
}

// ---- set up: 8 sealed weeks of one habit among others' seals ----
const h = await Habits.deploy();
const RUN = new Habit(1), OTHER = new Habit(2);
const D0 = dayOf('2027-01-04');
for (let i = 0; i < 8; i++) {
  await h.sealOnTime(RUN, D0 + 7n * BigInt(i), 4, 3);
  await h.sealOnTime(OTHER, D0 + 7n * BigInt(i), 1, 2);
}
const met = (n) => Array(n).fill([4, 3]);
// Private outputs of a streak call: 0 key, 1 first day, 2 root, then per
// checked week i: 3+2i opening {ticks, target}, 4+2i path.
const lastWeek = (count) => 3 + 2 * (count - 1);
const tampers = (count) => [
  ['last week ticks 4->5 (still met, not the sealed leaf)', [lastWeek(count), 0, new Uint8Array([5])]],
  ['last week ticks 4->2 (unmet)', [lastWeek(count), 0, new Uint8Array([2])]],
  ['last week path sibling changed', [lastWeek(count) + 1, 1, new Uint8Array(32).fill(7)]],
  ['first day +7', [1, 0, new Uint8Array([0x5d, 0x51])]],
];
const cases = [
  ['seal', async () => { await h.sealOnTime(RUN, D0 + 56n, 4, 3); return h.last; }, '',
    [['ticks 4->5 (leaf no longer the disclosed one)', [0, 1, new Uint8Array([5])]]]],
  ['streak4', async () => h.streak(4, RUN, D0, met(4), { nonce: bytes(5) }), 'count 4', tampers(4)],
  ['streak8', async () => h.streak(8, RUN, D0, met(8), { nonce: bytes(5) }), 'count 8', tampers(8)],
  ['streak8', async () => h.streak(8, RUN, D0, met(4), { nonce: bytes(5) }), 'count 4', tampers(4).slice(0, 1)],
];

console.log(`contract ${VARIANT}; proof server ${URL_} ${await fetch(`${URL_}/version`).then((r) => r.text())}; runs per circuit: ${RUNS}`);
const rows = [];
for (const [name, run, note, bad] of cases) {
  const res = await run();
  const pre = preimageOf(res, name);
  const k = zkir.Zkir.deserialize(material(name).ir).getK();
  let localCheck = 'ok';
  const t0 = performance.now();
  try { await zkir.check(pre, provider(name)); } catch (e) { localCheck = `FAILED ${e}`; }
  const checkMs = Math.round(performance.now() - t0);
  const times = [];
  let size = 0;
  for (let i = 0; i < RUNS; i++) {
    const p = await prove(name, pre);
    if (!p.ok) throw new Error(`${name}: prove failed ${p.status} ${p.text}`);
    times.push(Math.round(p.ms));
    size = p.size;
  }
  // Optional: prove in-process with the zkir-v3 WASM prover (LOCAL_PROVE=1).
  let localProveMs;
  if (process.env.LOCAL_PROVE) {
    const t1 = performance.now();
    const proof = await zkir.prove(pre, provider(name));
    localProveMs = `${Math.round(performance.now() - t1)} (${proof.length} B)`;
  }
  const tampered = [];
  for (const [what, t] of bad) {
    const tp = preimageOf(res, name, t);
    let local;
    try { await zkir.check(tp, provider(name)); local = 'ACCEPTED (bad)'; } catch (e) { local = `rejected: ${String(e).replace(/^Error: /, '').slice(0, 70)}`; }
    const p = await prove(name, tp);
    tampered.push({ what, local, server: p.ok ? 'PROVED (bad)' : `refused ${p.status}: ${p.text.slice(0, 70)}` });
  }
  const row = {
    circuit: name + (note ? ` (${note})` : ''),
    k,
    rows: 2 ** k,
    proverKeyMB: +(statSync(new URL(`${name}.prover`, keys)).size / 1e6).toFixed(1),
    verifierKeyB: statSync(new URL(`${name}.verifier`, keys)).size,
    proofB: size,
    gasCost: Object.fromEntries(Object.entries(res.gasCost ?? {}).map(([a, b]) => [a, String(b)])),
    proveMs: times,
    localCheck: `${localCheck} (${checkMs} ms)`,
    ...(localProveMs ? { localWasmProveMs: localProveMs } : {}),
    tampered,
  };
  console.log(JSON.stringify(row, null, 1));
}
