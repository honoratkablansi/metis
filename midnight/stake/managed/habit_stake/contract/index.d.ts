import type * as __compactRuntime from '@midnight-ntwrk/compact-runtime';

export enum SettleMode { referee = 0, self_settle = 1 }

export enum Forfeit { address = 0, lock = 1 }

export enum Outcome { met = 0, missed = 1, expired = 2 }

export type Stake = { staker: { bytes: Uint8Array };
                      referee: Uint8Array;
                      mode: SettleMode;
                      forfeit: Forfeit;
                      forfeit_to: { bytes: Uint8Array };
                      per_week: bigint;
                      start: bigint;
                      weeks: bigint;
                      grace: bigint
                    };

export type Witnesses<PS> = {
  referee_secret(context: __compactRuntime.WitnessContext<Ledger, PS>): [PS, Uint8Array];
}

export type ImpureCircuits<PS> = {
  stake(context: __compactRuntime.CircuitContext<PS>,
        id_0: Uint8Array,
        staker_0: { bytes: Uint8Array },
        referee_0: Uint8Array,
        mode_0: SettleMode,
        forfeit_0: Forfeit,
        forfeit_to_0: { bytes: Uint8Array },
        per_week_0: bigint,
        start_0: bigint,
        weeks_0: bigint,
        grace_0: bigint): Promise<__compactRuntime.CircuitResults<PS, []>>;
  settle(context: __compactRuntime.CircuitContext<PS>,
         id_0: Uint8Array,
         k_0: bigint,
         met_0: boolean): Promise<__compactRuntime.CircuitResults<PS, []>>;
  expire(context: __compactRuntime.CircuitContext<PS>,
         id_0: Uint8Array,
         k_0: bigint): Promise<__compactRuntime.CircuitResults<PS, []>>;
}

export type ProvableCircuits<PS> = {
  stake(context: __compactRuntime.CircuitContext<PS>,
        id_0: Uint8Array,
        staker_0: { bytes: Uint8Array },
        referee_0: Uint8Array,
        mode_0: SettleMode,
        forfeit_0: Forfeit,
        forfeit_to_0: { bytes: Uint8Array },
        per_week_0: bigint,
        start_0: bigint,
        weeks_0: bigint,
        grace_0: bigint): Promise<__compactRuntime.CircuitResults<PS, []>>;
  settle(context: __compactRuntime.CircuitContext<PS>,
         id_0: Uint8Array,
         k_0: bigint,
         met_0: boolean): Promise<__compactRuntime.CircuitResults<PS, []>>;
  expire(context: __compactRuntime.CircuitContext<PS>,
         id_0: Uint8Array,
         k_0: bigint): Promise<__compactRuntime.CircuitResults<PS, []>>;
}

export type PureCircuits = {
  WEEK_SECS(): bigint;
  MAX_WEEKS(): bigint;
  MIN_GRACE_SECS(): bigint;
  MAX_GRACE_SECS(): bigint;
  MAX_LEAD_SECS(): bigint;
  MAX_START(): bigint;
  referee_id(secret_0: Uint8Array): Uint8Array;
  total_of(per_week_0: bigint, weeks_0: bigint): bigint;
}

export type Circuits<PS> = {
  WEEK_SECS(context: __compactRuntime.CircuitContext<PS>): Promise<__compactRuntime.CircuitResults<PS, bigint>>;
  MAX_WEEKS(context: __compactRuntime.CircuitContext<PS>): Promise<__compactRuntime.CircuitResults<PS, bigint>>;
  MIN_GRACE_SECS(context: __compactRuntime.CircuitContext<PS>): Promise<__compactRuntime.CircuitResults<PS, bigint>>;
  MAX_GRACE_SECS(context: __compactRuntime.CircuitContext<PS>): Promise<__compactRuntime.CircuitResults<PS, bigint>>;
  MAX_LEAD_SECS(context: __compactRuntime.CircuitContext<PS>): Promise<__compactRuntime.CircuitResults<PS, bigint>>;
  MAX_START(context: __compactRuntime.CircuitContext<PS>): Promise<__compactRuntime.CircuitResults<PS, bigint>>;
  referee_id(context: __compactRuntime.CircuitContext<PS>, secret_0: Uint8Array): Promise<__compactRuntime.CircuitResults<PS, Uint8Array>>;
  total_of(context: __compactRuntime.CircuitContext<PS>,
           per_week_0: bigint,
           weeks_0: bigint): Promise<__compactRuntime.CircuitResults<PS, bigint>>;
  stake(context: __compactRuntime.CircuitContext<PS>,
        id_0: Uint8Array,
        staker_0: { bytes: Uint8Array },
        referee_0: Uint8Array,
        mode_0: SettleMode,
        forfeit_0: Forfeit,
        forfeit_to_0: { bytes: Uint8Array },
        per_week_0: bigint,
        start_0: bigint,
        weeks_0: bigint,
        grace_0: bigint): Promise<__compactRuntime.CircuitResults<PS, []>>;
  settle(context: __compactRuntime.CircuitContext<PS>,
         id_0: Uint8Array,
         k_0: bigint,
         met_0: boolean): Promise<__compactRuntime.CircuitResults<PS, []>>;
  expire(context: __compactRuntime.CircuitContext<PS>,
         id_0: Uint8Array,
         k_0: bigint): Promise<__compactRuntime.CircuitResults<PS, []>>;
}

export type Ledger = {
  stakes: {
    isEmpty(): boolean;
    size(): bigint;
    member(key_0: Uint8Array): boolean;
    lookup(key_0: Uint8Array): Stake;
    [Symbol.iterator](): Iterator<[Uint8Array, Stake]>
  };
  outcomes: {
    isEmpty(): boolean;
    size(): bigint;
    member(key_0: Uint8Array): boolean;
    lookup(key_0: Uint8Array): {
      isEmpty(): boolean;
      size(): bigint;
      member(key_1: bigint): boolean;
      lookup(key_1: bigint): Outcome;
      [Symbol.iterator](): Iterator<[bigint, Outcome]>
    }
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
