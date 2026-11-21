import type * as __compactRuntime from '@midnight-ntwrk/compact-runtime';

export enum ProposalKind { set_policy = 0,
                           add_lead = 1,
                           remove_lead = 2,
                           prune = 3,
                           remove_inactive = 4
}

export type Proposal = { kind: ProposalKind;
                         a: Uint8Array;
                         b: Uint8Array;
                         c: Uint8Array;
                         inactive_secs: bigint;
                         notice_secs: bigint;
                         nonce: Uint8Array
                       };

export type Notice = { target: Uint8Array; deadline: bigint; target_seen: bigint
                     };

export type Witnesses<PS> = {
  lead_secret(context: __compactRuntime.WitnessContext<Ledger, PS>): [PS, Uint8Array];
  next_secret(context: __compactRuntime.WitnessContext<Ledger, PS>): [PS, Uint8Array];
  payer_secret(context: __compactRuntime.WitnessContext<Ledger, PS>): [PS, Uint8Array];
}

export type ImpureCircuits<PS> = {
  propose(context: __compactRuntime.CircuitContext<PS>,
          p_0: Proposal,
          now_0: bigint): Promise<__compactRuntime.CircuitResults<PS, []>>;
  approve(context: __compactRuntime.CircuitContext<PS>,
          p_0: Proposal,
          now_0: bigint): Promise<__compactRuntime.CircuitResults<PS, []>>;
  adopt(context: __compactRuntime.CircuitContext<PS>, p_0: Proposal): Promise<__compactRuntime.CircuitResults<PS, []>>;
  adopt_inactive_start(context: __compactRuntime.CircuitContext<PS>,
                       p_0: Proposal,
                       now_0: bigint): Promise<__compactRuntime.CircuitResults<PS, []>>;
  adopt_inactive_finish(context: __compactRuntime.CircuitContext<PS>,
                        p_0: Proposal): Promise<__compactRuntime.CircuitResults<PS, []>>;
  check_in(context: __compactRuntime.CircuitContext<PS>, now_0: bigint): Promise<__compactRuntime.CircuitResults<PS, []>>;
  rotate_lead(context: __compactRuntime.CircuitContext<PS>,
              old_id_0: Uint8Array,
              new_id_0: Uint8Array,
              new_next_0: Uint8Array): Promise<__compactRuntime.CircuitResults<PS, []>>;
  rotate_member(context: __compactRuntime.CircuitContext<PS>,
                old_id_0: Uint8Array,
                new_id_0: Uint8Array,
                new_next_0: Uint8Array): Promise<__compactRuntime.CircuitResults<PS, []>>;
  add_member(context: __compactRuntime.CircuitContext<PS>,
             id_0: Uint8Array,
             next_0: Uint8Array,
             identity_0: Uint8Array): Promise<__compactRuntime.CircuitResults<PS, []>>;
  remove_member(context: __compactRuntime.CircuitContext<PS>, id_0: Uint8Array): Promise<__compactRuntime.CircuitResults<PS, []>>;
  anchor_batch(context: __compactRuntime.CircuitContext<PS>, root_0: Uint8Array): Promise<__compactRuntime.CircuitResults<PS, []>>;
}

export type ProvableCircuits<PS> = {
  propose(context: __compactRuntime.CircuitContext<PS>,
          p_0: Proposal,
          now_0: bigint): Promise<__compactRuntime.CircuitResults<PS, []>>;
  approve(context: __compactRuntime.CircuitContext<PS>,
          p_0: Proposal,
          now_0: bigint): Promise<__compactRuntime.CircuitResults<PS, []>>;
  adopt(context: __compactRuntime.CircuitContext<PS>, p_0: Proposal): Promise<__compactRuntime.CircuitResults<PS, []>>;
  adopt_inactive_start(context: __compactRuntime.CircuitContext<PS>,
                       p_0: Proposal,
                       now_0: bigint): Promise<__compactRuntime.CircuitResults<PS, []>>;
  adopt_inactive_finish(context: __compactRuntime.CircuitContext<PS>,
                        p_0: Proposal): Promise<__compactRuntime.CircuitResults<PS, []>>;
  check_in(context: __compactRuntime.CircuitContext<PS>, now_0: bigint): Promise<__compactRuntime.CircuitResults<PS, []>>;
  rotate_lead(context: __compactRuntime.CircuitContext<PS>,
              old_id_0: Uint8Array,
              new_id_0: Uint8Array,
              new_next_0: Uint8Array): Promise<__compactRuntime.CircuitResults<PS, []>>;
  rotate_member(context: __compactRuntime.CircuitContext<PS>,
                old_id_0: Uint8Array,
                new_id_0: Uint8Array,
                new_next_0: Uint8Array): Promise<__compactRuntime.CircuitResults<PS, []>>;
  add_member(context: __compactRuntime.CircuitContext<PS>,
             id_0: Uint8Array,
             next_0: Uint8Array,
             identity_0: Uint8Array): Promise<__compactRuntime.CircuitResults<PS, []>>;
  remove_member(context: __compactRuntime.CircuitContext<PS>, id_0: Uint8Array): Promise<__compactRuntime.CircuitResults<PS, []>>;
  anchor_batch(context: __compactRuntime.CircuitContext<PS>, root_0: Uint8Array): Promise<__compactRuntime.CircuitResults<PS, []>>;
}

export type PureCircuits = {
  MIN_INACTIVE_SECS(): bigint;
  MIN_NOTICE_SECS(): bigint;
  MAX_SKEW_SECS(): bigint;
  lead_id(secret_0: Uint8Array): Uint8Array;
  member_id(secret_0: Uint8Array): Uint8Array;
  payer_id(secret_0: Uint8Array): Uint8Array;
  next_commitment(next_0: Uint8Array): Uint8Array;
  proposal_hash(p_0: Proposal): Uint8Array;
}

export type Circuits<PS> = {
  MIN_INACTIVE_SECS(context: __compactRuntime.CircuitContext<PS>): Promise<__compactRuntime.CircuitResults<PS, bigint>>;
  MIN_NOTICE_SECS(context: __compactRuntime.CircuitContext<PS>): Promise<__compactRuntime.CircuitResults<PS, bigint>>;
  MAX_SKEW_SECS(context: __compactRuntime.CircuitContext<PS>): Promise<__compactRuntime.CircuitResults<PS, bigint>>;
  lead_id(context: __compactRuntime.CircuitContext<PS>, secret_0: Uint8Array): Promise<__compactRuntime.CircuitResults<PS, Uint8Array>>;
  member_id(context: __compactRuntime.CircuitContext<PS>, secret_0: Uint8Array): Promise<__compactRuntime.CircuitResults<PS, Uint8Array>>;
  payer_id(context: __compactRuntime.CircuitContext<PS>, secret_0: Uint8Array): Promise<__compactRuntime.CircuitResults<PS, Uint8Array>>;
  next_commitment(context: __compactRuntime.CircuitContext<PS>,
                  next_0: Uint8Array): Promise<__compactRuntime.CircuitResults<PS, Uint8Array>>;
  proposal_hash(context: __compactRuntime.CircuitContext<PS>, p_0: Proposal): Promise<__compactRuntime.CircuitResults<PS, Uint8Array>>;
  propose(context: __compactRuntime.CircuitContext<PS>,
          p_0: Proposal,
          now_0: bigint): Promise<__compactRuntime.CircuitResults<PS, []>>;
  approve(context: __compactRuntime.CircuitContext<PS>,
          p_0: Proposal,
          now_0: bigint): Promise<__compactRuntime.CircuitResults<PS, []>>;
  adopt(context: __compactRuntime.CircuitContext<PS>, p_0: Proposal): Promise<__compactRuntime.CircuitResults<PS, []>>;
  adopt_inactive_start(context: __compactRuntime.CircuitContext<PS>,
                       p_0: Proposal,
                       now_0: bigint): Promise<__compactRuntime.CircuitResults<PS, []>>;
  adopt_inactive_finish(context: __compactRuntime.CircuitContext<PS>,
                        p_0: Proposal): Promise<__compactRuntime.CircuitResults<PS, []>>;
  check_in(context: __compactRuntime.CircuitContext<PS>, now_0: bigint): Promise<__compactRuntime.CircuitResults<PS, []>>;
  rotate_lead(context: __compactRuntime.CircuitContext<PS>,
              old_id_0: Uint8Array,
              new_id_0: Uint8Array,
              new_next_0: Uint8Array): Promise<__compactRuntime.CircuitResults<PS, []>>;
  rotate_member(context: __compactRuntime.CircuitContext<PS>,
                old_id_0: Uint8Array,
                new_id_0: Uint8Array,
                new_next_0: Uint8Array): Promise<__compactRuntime.CircuitResults<PS, []>>;
  add_member(context: __compactRuntime.CircuitContext<PS>,
             id_0: Uint8Array,
             next_0: Uint8Array,
             identity_0: Uint8Array): Promise<__compactRuntime.CircuitResults<PS, []>>;
  remove_member(context: __compactRuntime.CircuitContext<PS>, id_0: Uint8Array): Promise<__compactRuntime.CircuitResults<PS, []>>;
  anchor_batch(context: __compactRuntime.CircuitContext<PS>, root_0: Uint8Array): Promise<__compactRuntime.CircuitResults<PS, []>>;
}

export type Ledger = {
  readonly policy: Uint8Array;
  readonly leads: Uint8Array[];
  lead_next: {
    isEmpty(): boolean;
    size(): bigint;
    member(key_0: Uint8Array): boolean;
    lookup(key_0: Uint8Array): Uint8Array;
    [Symbol.iterator](): Iterator<[Uint8Array, Uint8Array]>
  };
  lead_identity: {
    isEmpty(): boolean;
    size(): bigint;
    member(key_0: Uint8Array): boolean;
    lookup(key_0: Uint8Array): Uint8Array;
    [Symbol.iterator](): Iterator<[Uint8Array, Uint8Array]>
  };
  last_seen: {
    isEmpty(): boolean;
    size(): bigint;
    member(key_0: Uint8Array): boolean;
    lookup(key_0: Uint8Array): bigint;
    [Symbol.iterator](): Iterator<[Uint8Array, bigint]>
  };
  members: {
    isEmpty(): boolean;
    size(): bigint;
    member(key_0: Uint8Array): boolean;
    lookup(key_0: Uint8Array): Uint8Array;
    [Symbol.iterator](): Iterator<[Uint8Array, Uint8Array]>
  };
  member_identity: {
    isEmpty(): boolean;
    size(): bigint;
    member(key_0: Uint8Array): boolean;
    lookup(key_0: Uint8Array): Uint8Array;
    [Symbol.iterator](): Iterator<[Uint8Array, Uint8Array]>
  };
  readonly payer: Uint8Array;
  anchors: {
    isEmpty(): boolean;
    size(): bigint;
    member(elem_0: Uint8Array): boolean;
    [Symbol.iterator](): Iterator<Uint8Array>
  };
  readonly inactive_secs: bigint;
  readonly notice_secs: bigint;
  approvals: {
    isEmpty(): boolean;
    size(): bigint;
    member(key_0: Uint8Array): boolean;
    lookup(key_0: Uint8Array): {
      isEmpty(): boolean;
      size(): bigint;
      member(elem_0: Uint8Array): boolean;
      [Symbol.iterator](): Iterator<Uint8Array>
    }
  };
  adopted: {
    isEmpty(): boolean;
    size(): bigint;
    member(elem_0: Uint8Array): boolean;
    [Symbol.iterator](): Iterator<Uint8Array>
  };
  prunes: {
    isEmpty(): boolean;
    size(): bigint;
    member(elem_0: Uint8Array): boolean;
    [Symbol.iterator](): Iterator<Uint8Array>
  };
  notices: {
    isEmpty(): boolean;
    size(): bigint;
    member(key_0: Uint8Array): boolean;
    lookup(key_0: Uint8Array): Notice;
    [Symbol.iterator](): Iterator<[Uint8Array, Notice]>
  };
  readonly epoch: bigint;
}

export declare class Contract<PS = any, W extends Witnesses<PS> = Witnesses<PS>> {
  witnesses: W;
  circuits: Circuits<PS>;
  impureCircuits: ImpureCircuits<PS>;
  provableCircuits: ProvableCircuits<PS>;
  constructor(witnesses: W);
  initialState(context: __compactRuntime.ConstructorContext<PS>,
               policy_hash_0: Uint8Array,
               first_lead_0: Uint8Array,
               first_next_0: Uint8Array,
               first_identity_0: Uint8Array,
               payer_chain_id_0: Uint8Array,
               inactive_0: bigint,
               notice_0: bigint): Promise<__compactRuntime.ConstructorResult<PS>>;
}

export declare function ledger(state: __compactRuntime.StateValue | __compactRuntime.ChargedState): Ledger;
export declare const pureCircuits: PureCircuits;
export declare const expectedVk: Record<string, string>;
export declare const circuitSignatures: __compactRuntime.CircuitSignatures;
export declare const declaredInterfaces: __compactRuntime.DeclaredInterfaces;
