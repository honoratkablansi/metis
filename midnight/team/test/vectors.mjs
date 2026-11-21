// Golden vectors for the hashes Rust must reproduce (`npm run vectors`).
// Computes each hash with the compiled contract's pure circuits and checks it
// against an independent SHA-256 over an explicit byte layout. Exits non-zero
// on any mismatch.
import { createHash } from 'node:crypto';
import { pureCircuits, ProposalKind, bytes, hex } from './harness.mjs';

const sha256 = (...parts) => {
  const h = createHash('sha256');
  for (const p of parts) h.update(p);
  return new Uint8Array(h.digest());
};
// pad(32, "…"): UTF-8 bytes, zero-padded on the right to 32.
const pad32 = (s) => {
  const b = new Uint8Array(32);
  b.set(Buffer.from(s, 'utf8'));
  return b;
};
const u8 = (n) => Uint8Array.of(Number(n));
const u64le = (n) => {
  const b = Buffer.alloc(8);
  b.writeBigUInt64LE(BigInt(n));
  return new Uint8Array(b);
};

let failed = false;
const check = (name, got, want, layout) => {
  const ok = hex(got) === hex(want);
  if (!ok) failed = true;
  console.log(`${ok ? 'OK  ' : 'FAIL'} ${name}\n     ${hex(got)}\n     = SHA-256(${layout})${ok ? '' : `\n     expected ${hex(want)}`}`);
};

const s1 = bytes(0x01);
const s2 = bytes(0x02);

check('lead_id(0x01*32)', pureCircuits.lead_id(s1),
  sha256(pad32('metis:team:lead'), s1), 'pad32("metis:team:lead") || secret');
check('member_id(0x01*32)', pureCircuits.member_id(s1),
  sha256(pad32('metis:team:member'), s1), 'pad32("metis:team:member") || secret');
check('payer_id(0x01*32)', pureCircuits.payer_id(s1),
  sha256(pad32('metis:team:payer'), s1), 'pad32("metis:team:payer") || secret');
check('next_commitment(0x02*32)', pureCircuits.next_commitment(s2),
  sha256(pad32('metis:team:next'), s2), 'pad32("metis:team:next") || next secret');

const p = {
  kind: ProposalKind.set_policy,
  a: bytes(0x11),
  b: bytes(0x22),
  c: bytes(0x00),
  inactive_secs: 7_776_000n, // 90 days
  notice_secs: 2_592_000n, // 30 days
  nonce: bytes(0x33),
};
const ph = pureCircuits.proposal_hash(p);
check('proposal_hash(set_policy a=0x11*32 b=0x22*32 c=0 inactive=7776000 notice=2592000 nonce=0x33*32)',
  ph,
  sha256(pad32('metis:team:proposal'), u8(p.kind), p.a, p.b, p.c, u64le(p.inactive_secs), u64le(p.notice_secs), p.nonce),
  'pad32("metis:team:proposal") || kind:u8 || a || b || c || inactive_secs:u64-LE || notice_secs:u64-LE || nonce');

// A second proposal with every byte of the integers distinct pins down
// byte order and width.
const p2 = { ...p, kind: ProposalKind.remove_inactive, inactive_secs: 0x0102030405060708n, notice_secs: 0xf1f2f3f4f5f6f7f8n };
check('proposal_hash(remove_inactive, inactive=0x0102030405060708, notice=0xf1f2f3f4f5f6f7f8)',
  pureCircuits.proposal_hash(p2),
  sha256(pad32('metis:team:proposal'), u8(p2.kind), p2.a, p2.b, p2.c, u64le(p2.inactive_secs), u64le(p2.notice_secs), p2.nonce),
  'same layout');

process.exit(failed ? 1 : 0);
