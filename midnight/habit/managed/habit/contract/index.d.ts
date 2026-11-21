import type * as __compactRuntime from '@midnight-ntwrk/compact-runtime';

export type SealOpening = { key: Uint8Array; ticks: bigint; target: bigint };

export type WeekOpening = { ticks: bigint; target: bigint };

export type Witnesses<PS> = {
  seal_opening(context: __compactRuntime.WitnessContext<Ledger, PS>): [PS, SealOpening];
  habit_key(context: __compactRuntime.WitnessContext<Ledger, PS>): [PS, Uint8Array];
  first_day(context: __compactRuntime.WitnessContext<Ledger, PS>): [PS, bigint];
  week_opening(context: __compactRuntime.WitnessContext<Ledger, PS>, i_0: bigint): [PS, WeekOpening];
  week_path(context: __compactRuntime.WitnessContext<Ledger, PS>,
            leaf_0: Uint8Array): [PS, { leaf: Uint8Array,
                                        path: { sibling: { field: bigint },
                                                goes_left: boolean
                                              }[]
                                      }];
  streak_root(context: __compactRuntime.WitnessContext<Ledger, PS>): [PS, { field: bigint
                                                                          }];
}

export type ImpureCircuits<PS> = {
  seal(context: __compactRuntime.CircuitContext<PS>, day_0: bigint): Promise<__compactRuntime.CircuitResults<PS, []>>;
  streak4(context: __compactRuntime.CircuitContext<PS>,
          count_0: bigint,
          min_target_0: bigint,
          not_before_0: bigint,
          nonce_0: Uint8Array): Promise<__compactRuntime.CircuitResults<PS, Uint8Array>>;
  streak8(context: __compactRuntime.CircuitContext<PS>,
          count_0: bigint,
          min_target_0: bigint,
          not_before_0: bigint,
          nonce_0: Uint8Array): Promise<__compactRuntime.CircuitResults<PS, Uint8Array>>;
}

export type ProvableCircuits<PS> = {
  seal(context: __compactRuntime.CircuitContext<PS>, day_0: bigint): Promise<__compactRuntime.CircuitResults<PS, []>>;
  streak4(context: __compactRuntime.CircuitContext<PS>,
          count_0: bigint,
          min_target_0: bigint,
          not_before_0: bigint,
          nonce_0: Uint8Array): Promise<__compactRuntime.CircuitResults<PS, Uint8Array>>;
  streak8(context: __compactRuntime.CircuitContext<PS>,
          count_0: bigint,
          min_target_0: bigint,
          not_before_0: bigint,
          nonce_0: Uint8Array): Promise<__compactRuntime.CircuitResults<PS, Uint8Array>>;
}

export type PureCircuits = {
  leaf_v2(key_0: Uint8Array, day_0: bigint, ticks_0: bigint, target_0: bigint): Uint8Array;
  habit_tag(key_0: Uint8Array, nonce_0: Uint8Array): Uint8Array;
}

export type Circuits<PS> = {
  leaf_v2(context: __compactRuntime.CircuitContext<PS>,
          key_0: Uint8Array,
          day_0: bigint,
          ticks_0: bigint,
          target_0: bigint): Promise<__compactRuntime.CircuitResults<PS, Uint8Array>>;
  habit_tag(context: __compactRuntime.CircuitContext<PS>,
            key_0: Uint8Array,
            nonce_0: Uint8Array): Promise<__compactRuntime.CircuitResults<PS, Uint8Array>>;
  seal(context: __compactRuntime.CircuitContext<PS>, day_0: bigint): Promise<__compactRuntime.CircuitResults<PS, []>>;
  streak4(context: __compactRuntime.CircuitContext<PS>,
          count_0: bigint,
          min_target_0: bigint,
          not_before_0: bigint,
          nonce_0: Uint8Array): Promise<__compactRuntime.CircuitResults<PS, Uint8Array>>;
  streak8(context: __compactRuntime.CircuitContext<PS>,
          count_0: bigint,
          min_target_0: bigint,
          not_before_0: bigint,
          nonce_0: Uint8Array): Promise<__compactRuntime.CircuitResults<PS, Uint8Array>>;
}

export type Ledger = {
  seals: {
    isFull(): boolean;
    checkRoot(rt_0: { field: bigint }): boolean;
    root(): __compactRuntime.MerkleTreeDigest;
    firstFree(): bigint;
    pathForLeaf(index_0: bigint, leaf_0: Uint8Array): __compactRuntime.MerkleTreePath<Uint8Array>;
    findPathForLeaf(leaf_0: Uint8Array): __compactRuntime.MerkleTreePath<Uint8Array> | undefined;
    history(): Iterator<__compactRuntime.MerkleTreeDigest>
  };
}

export declare class Contract<PS = any, W extends Witnesses<PS> = Witnesses<PS>> {
  witnesses: W;
  circuits: Circuits<PS>;
  impureCircuits: ImpureCircuits<PS>;
  provableCircuits: ProvableCircuits<PS>;
  constructor(witnesses: W);
  initialState(context: __compactRuntime.ConstructorContext<PS>): Promise<__compactRuntime.ConstructorResult<PS>>;
}

export declare function ledger(state: __compactRuntime.StateValue | __compactRuntime.ChargedState): Ledger;
export declare const pureCircuits: PureCircuits;
export declare const expectedVk: Record<string, string>;
export declare const circuitSignatures: __compactRuntime.CircuitSignatures;
export declare const declaredInterfaces: __compactRuntime.DeclaredInterfaces;
