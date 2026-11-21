import * as __compactRuntime from '@midnight-ntwrk/compact-runtime';
__compactRuntime.checkRuntimeVersion('0.21.0');

export var SettleMode;
(function (SettleMode) {
  SettleMode[SettleMode['referee'] = 0] = 'referee';
  SettleMode[SettleMode['self_settle'] = 1] = 'self_settle';
})(SettleMode || (SettleMode = {}));

export var Forfeit;
(function (Forfeit) {
  Forfeit[Forfeit['address'] = 0] = 'address';
  Forfeit[Forfeit['lock'] = 1] = 'lock';
})(Forfeit || (Forfeit = {}));

export var Outcome;
(function (Outcome) {
  Outcome[Outcome['met'] = 0] = 'met';
  Outcome[Outcome['missed'] = 1] = 'missed';
  Outcome[Outcome['expired'] = 2] = 'expired';
})(Outcome || (Outcome = {}));

const _descriptor_0 = new __compactRuntime.CompactTypeBytes(32);

const _descriptor_1 = new __compactRuntime.CompactTypeUnsignedInteger(255n, 1);

const _descriptor_2 = new __compactRuntime.CompactTypeEnum(2, 1);

const _descriptor_3 = new __compactRuntime.CompactTypeUnsignedInteger(18446744073709551615n, 8);

const _descriptor_4 = __compactRuntime.CompactTypeBoolean;

class _UserAddress_0 {
  alignment() {
    return _descriptor_0.alignment();
  }
  fromValue(value_0) {
    return {
      bytes: _descriptor_0.fromValue(value_0)
    }
  }
  toValue(value_0) {
    return _descriptor_0.toValue(value_0.bytes);
  }
}

const _descriptor_5 = new _UserAddress_0();

const _descriptor_6 = new __compactRuntime.CompactTypeEnum(1, 1);

const _descriptor_7 = new __compactRuntime.CompactTypeEnum(1, 1);

const _descriptor_8 = new __compactRuntime.CompactTypeUnsignedInteger(4294967295n, 4);

class _Stake_0 {
  alignment() {
    return _descriptor_5.alignment().concat(_descriptor_0.alignment().concat(_descriptor_6.alignment().concat(_descriptor_7.alignment().concat(_descriptor_5.alignment().concat(_descriptor_3.alignment().concat(_descriptor_3.alignment().concat(_descriptor_1.alignment().concat(_descriptor_8.alignment()))))))));
  }
  fromValue(value_0) {
    return {
      staker: _descriptor_5.fromValue(value_0),
      referee: _descriptor_0.fromValue(value_0),
      mode: _descriptor_6.fromValue(value_0),
      forfeit: _descriptor_7.fromValue(value_0),
      forfeit_to: _descriptor_5.fromValue(value_0),
      per_week: _descriptor_3.fromValue(value_0),
      start: _descriptor_3.fromValue(value_0),
      weeks: _descriptor_1.fromValue(value_0),
      grace: _descriptor_8.fromValue(value_0)
    }
  }
  toValue(value_0) {
    return _descriptor_5.toValue(value_0.staker).concat(_descriptor_0.toValue(value_0.referee).concat(_descriptor_6.toValue(value_0.mode).concat(_descriptor_7.toValue(value_0.forfeit).concat(_descriptor_5.toValue(value_0.forfeit_to).concat(_descriptor_3.toValue(value_0.per_week).concat(_descriptor_3.toValue(value_0.start).concat(_descriptor_1.toValue(value_0.weeks).concat(_descriptor_8.toValue(value_0.grace)))))))));
  }
}

const _descriptor_9 = new _Stake_0();

const _descriptor_10 = new __compactRuntime.CompactTypeUnsignedInteger(340282366920938463463374607431768211455n, 16);

class _Either_0 {
  alignment() {
    return _descriptor_4.alignment().concat(_descriptor_0.alignment().concat(_descriptor_0.alignment()));
  }
  fromValue(value_0) {
    return {
      is_left: _descriptor_4.fromValue(value_0),
      left: _descriptor_0.fromValue(value_0),
      right: _descriptor_0.fromValue(value_0)
    }
  }
  toValue(value_0) {
    return _descriptor_4.toValue(value_0.is_left).concat(_descriptor_0.toValue(value_0.left).concat(_descriptor_0.toValue(value_0.right)));
  }
}

const _descriptor_11 = new _Either_0();

const _descriptor_12 = new __compactRuntime.CompactTypeVector(2, _descriptor_0);

class _ContractAddress_0 {
  alignment() {
    return _descriptor_0.alignment();
  }
  fromValue(value_0) {
    return {
      bytes: _descriptor_0.fromValue(value_0)
    }
  }
  toValue(value_0) {
    return _descriptor_0.toValue(value_0.bytes);
  }
}

const _descriptor_13 = new _ContractAddress_0();

class _Either_1 {
  alignment() {
    return _descriptor_4.alignment().concat(_descriptor_13.alignment().concat(_descriptor_5.alignment()));
  }
  fromValue(value_0) {
    return {
      is_left: _descriptor_4.fromValue(value_0),
      left: _descriptor_13.fromValue(value_0),
      right: _descriptor_5.fromValue(value_0)
    }
  }
  toValue(value_0) {
    return _descriptor_4.toValue(value_0.is_left).concat(_descriptor_13.toValue(value_0.left).concat(_descriptor_5.toValue(value_0.right)));
  }
}

const _descriptor_14 = new _Either_1();

class _Maybe_0 {
  alignment() {
    return _descriptor_4.alignment().concat(_descriptor_14.alignment());
  }
  fromValue(value_0) {
    return {
      is_some: _descriptor_4.fromValue(value_0),
      value: _descriptor_14.fromValue(value_0)
    }
  }
  toValue(value_0) {
    return _descriptor_4.toValue(value_0.is_some).concat(_descriptor_14.toValue(value_0.value));
  }
}

const _descriptor_15 = new _Maybe_0();

export class Contract {
  witnesses;
  constructor(...args_0) {
    if (args_0.length !== 1) {
      throw new __compactRuntime.CompactError(`Contract constructor: expected 1 argument, received ${args_0.length}`);
    }
    const witnesses_0 = args_0[0];
    if (typeof(witnesses_0) !== 'object') {
      throw new __compactRuntime.CompactError('first (witnesses) argument to Contract constructor is not an object');
    }
    if (typeof(witnesses_0.referee_secret) !== 'function') {
      throw new __compactRuntime.CompactError('first (witnesses) argument to Contract constructor does not contain a function-valued field named referee_secret');
    }
    this.witnesses = witnesses_0;
    this.circuits = {
      async WEEK_SECS(context, ...args_1) {
        return { result: pureCircuits.WEEK_SECS(...args_1), context };
      },
      async MAX_WEEKS(context, ...args_1) {
        return { result: pureCircuits.MAX_WEEKS(...args_1), context };
      },
      async MIN_GRACE_SECS(context, ...args_1) {
        return { result: pureCircuits.MIN_GRACE_SECS(...args_1), context };
      },
      async MAX_GRACE_SECS(context, ...args_1) {
        return { result: pureCircuits.MAX_GRACE_SECS(...args_1), context };
      },
      async MAX_LEAD_SECS(context, ...args_1) {
        return { result: pureCircuits.MAX_LEAD_SECS(...args_1), context };
      },
      async MAX_START(context, ...args_1) {
        return { result: pureCircuits.MAX_START(...args_1), context };
      },
      async referee_id(context, ...args_1) {
        return { result: pureCircuits.referee_id(...args_1), context };
      },
      async total_of(context, ...args_1) {
        return { result: pureCircuits.total_of(...args_1), context };
      },
      stake: async (...args_1) => {
        if (args_1.length !== 11) {
          throw new __compactRuntime.CompactError(`stake: expected 11 arguments (as invoked from Typescript), received ${args_1.length}`);
        }
        const contextOrig_0 = args_1[0];
        const id_0 = args_1[1];
        const staker_0 = args_1[2];
        const referee_0 = args_1[3];
        const mode_0 = args_1[4];
        const forfeit_0 = args_1[5];
        const forfeit_to_0 = args_1[6];
        const per_week_0 = args_1[7];
        const start_0 = args_1[8];
        const weeks_0 = args_1[9];
        const grace_0 = args_1[10];
        if (!(typeof(contextOrig_0) === 'object' && contextOrig_0.callContext.currentQueryContext != undefined)) {
          __compactRuntime.typeError('stake',
                                     'argument 1 (as invoked from Typescript)',
                                     'habit_stake_dev.compact line 168 char 1',
                                     'CircuitContext',
                                     contextOrig_0)
        }
        if (!(id_0.buffer instanceof ArrayBuffer && id_0.BYTES_PER_ELEMENT === 1 && id_0.length === 32)) {
          __compactRuntime.typeError('stake',
                                     'argument 1 (argument 2 as invoked from Typescript)',
                                     'habit_stake_dev.compact line 168 char 1',
                                     'Bytes<32>',
                                     id_0)
        }
        if (!(typeof(staker_0) === 'object' && staker_0.bytes.buffer instanceof ArrayBuffer && staker_0.bytes.BYTES_PER_ELEMENT === 1 && staker_0.bytes.length === 32)) {
          __compactRuntime.typeError('stake',
                                     'argument 2 (argument 3 as invoked from Typescript)',
                                     'habit_stake_dev.compact line 168 char 1',
                                     'struct UserAddress<bytes: Bytes<32>>',
                                     staker_0)
        }
        if (!(referee_0.buffer instanceof ArrayBuffer && referee_0.BYTES_PER_ELEMENT === 1 && referee_0.length === 32)) {
          __compactRuntime.typeError('stake',
                                     'argument 3 (argument 4 as invoked from Typescript)',
                                     'habit_stake_dev.compact line 168 char 1',
                                     'Bytes<32>',
                                     referee_0)
        }
        if (!(typeof(mode_0) === 'number' && mode_0 >= 0 && mode_0 <= 1)) {
          __compactRuntime.typeError('stake',
                                     'argument 4 (argument 5 as invoked from Typescript)',
                                     'habit_stake_dev.compact line 168 char 1',
                                     'Enum<SettleMode, referee, self_settle>',
                                     mode_0)
        }
        if (!(typeof(forfeit_0) === 'number' && forfeit_0 >= 0 && forfeit_0 <= 1)) {
          __compactRuntime.typeError('stake',
                                     'argument 5 (argument 6 as invoked from Typescript)',
                                     'habit_stake_dev.compact line 168 char 1',
                                     'Enum<Forfeit, address, lock>',
                                     forfeit_0)
        }
        if (!(typeof(forfeit_to_0) === 'object' && forfeit_to_0.bytes.buffer instanceof ArrayBuffer && forfeit_to_0.bytes.BYTES_PER_ELEMENT === 1 && forfeit_to_0.bytes.length === 32)) {
          __compactRuntime.typeError('stake',
                                     'argument 6 (argument 7 as invoked from Typescript)',
                                     'habit_stake_dev.compact line 168 char 1',
                                     'struct UserAddress<bytes: Bytes<32>>',
                                     forfeit_to_0)
        }
        if (!(typeof(per_week_0) === 'bigint' && per_week_0 >= 0n && per_week_0 <= 18446744073709551615n)) {
          __compactRuntime.typeError('stake',
                                     'argument 7 (argument 8 as invoked from Typescript)',
                                     'habit_stake_dev.compact line 168 char 1',
                                     'Uint<0..18446744073709551616>',
                                     per_week_0)
        }
        if (!(typeof(start_0) === 'bigint' && start_0 >= 0n && start_0 <= 18446744073709551615n)) {
          __compactRuntime.typeError('stake',
                                     'argument 8 (argument 9 as invoked from Typescript)',
                                     'habit_stake_dev.compact line 168 char 1',
                                     'Uint<0..18446744073709551616>',
                                     start_0)
        }
        if (!(typeof(weeks_0) === 'bigint' && weeks_0 >= 0n && weeks_0 <= 255n)) {
          __compactRuntime.typeError('stake',
                                     'argument 9 (argument 10 as invoked from Typescript)',
                                     'habit_stake_dev.compact line 168 char 1',
                                     'Uint<0..256>',
                                     weeks_0)
        }
        if (!(typeof(grace_0) === 'bigint' && grace_0 >= 0n && grace_0 <= 4294967295n)) {
          __compactRuntime.typeError('stake',
                                     'argument 10 (argument 11 as invoked from Typescript)',
                                     'habit_stake_dev.compact line 168 char 1',
                                     'Uint<0..4294967296>',
                                     grace_0)
        }
        const context = __compactRuntime.copyCircuitContext(contextOrig_0);
        const partialProofData = {
          input: {
            value: _descriptor_0.toValue(id_0).concat(_descriptor_5.toValue(staker_0).concat(_descriptor_0.toValue(referee_0).concat(_descriptor_6.toValue(mode_0).concat(_descriptor_7.toValue(forfeit_0).concat(_descriptor_5.toValue(forfeit_to_0).concat(_descriptor_3.toValue(per_week_0).concat(_descriptor_3.toValue(start_0).concat(_descriptor_1.toValue(weeks_0).concat(_descriptor_8.toValue(grace_0)))))))))),
            alignment: _descriptor_0.alignment().concat(_descriptor_5.alignment().concat(_descriptor_0.alignment().concat(_descriptor_6.alignment().concat(_descriptor_7.alignment().concat(_descriptor_5.alignment().concat(_descriptor_3.alignment().concat(_descriptor_3.alignment().concat(_descriptor_1.alignment().concat(_descriptor_8.alignment())))))))))
          },
          output: undefined,
          publicTranscript: [],
          privateTranscriptOutputs: []
        };
        const result_0 = await this._stake_0(context,
                                             partialProofData,
                                             id_0,
                                             staker_0,
                                             referee_0,
                                             mode_0,
                                             forfeit_0,
                                             forfeit_to_0,
                                             per_week_0,
                                             start_0,
                                             weeks_0,
                                             grace_0);
        partialProofData.output = { value: [], alignment: [] };
        __compactRuntime.finalizeCallProofData(context, partialProofData);
        return { result: result_0, context: context, gasCost: context.callContext.currentGasCost };
      },
      settle: async (...args_1) => {
        if (args_1.length !== 4) {
          throw new __compactRuntime.CompactError(`settle: expected 4 arguments (as invoked from Typescript), received ${args_1.length}`);
        }
        const contextOrig_0 = args_1[0];
        const id_0 = args_1[1];
        const k_0 = args_1[2];
        const met_0 = args_1[3];
        if (!(typeof(contextOrig_0) === 'object' && contextOrig_0.callContext.currentQueryContext != undefined)) {
          __compactRuntime.typeError('settle',
                                     'argument 1 (as invoked from Typescript)',
                                     'habit_stake_dev.compact line 214 char 1',
                                     'CircuitContext',
                                     contextOrig_0)
        }
        if (!(id_0.buffer instanceof ArrayBuffer && id_0.BYTES_PER_ELEMENT === 1 && id_0.length === 32)) {
          __compactRuntime.typeError('settle',
                                     'argument 1 (argument 2 as invoked from Typescript)',
                                     'habit_stake_dev.compact line 214 char 1',
                                     'Bytes<32>',
                                     id_0)
        }
        if (!(typeof(k_0) === 'bigint' && k_0 >= 0n && k_0 <= 255n)) {
          __compactRuntime.typeError('settle',
                                     'argument 2 (argument 3 as invoked from Typescript)',
                                     'habit_stake_dev.compact line 214 char 1',
                                     'Uint<0..256>',
                                     k_0)
        }
        if (!(typeof(met_0) === 'boolean')) {
          __compactRuntime.typeError('settle',
                                     'argument 3 (argument 4 as invoked from Typescript)',
                                     'habit_stake_dev.compact line 214 char 1',
                                     'Boolean',
                                     met_0)
        }
        const context = __compactRuntime.copyCircuitContext(contextOrig_0);
        const partialProofData = {
          input: {
            value: _descriptor_0.toValue(id_0).concat(_descriptor_1.toValue(k_0).concat(_descriptor_4.toValue(met_0))),
            alignment: _descriptor_0.alignment().concat(_descriptor_1.alignment().concat(_descriptor_4.alignment()))
          },
          output: undefined,
          publicTranscript: [],
          privateTranscriptOutputs: []
        };
        const result_0 = await this._settle_0(context,
                                              partialProofData,
                                              id_0,
                                              k_0,
                                              met_0);
        partialProofData.output = { value: [], alignment: [] };
        __compactRuntime.finalizeCallProofData(context, partialProofData);
        return { result: result_0, context: context, gasCost: context.callContext.currentGasCost };
      },
      expire: async (...args_1) => {
        if (args_1.length !== 3) {
          throw new __compactRuntime.CompactError(`expire: expected 3 arguments (as invoked from Typescript), received ${args_1.length}`);
        }
        const contextOrig_0 = args_1[0];
        const id_0 = args_1[1];
        const k_0 = args_1[2];
        if (!(typeof(contextOrig_0) === 'object' && contextOrig_0.callContext.currentQueryContext != undefined)) {
          __compactRuntime.typeError('expire',
                                     'argument 1 (as invoked from Typescript)',
                                     'habit_stake_dev.compact line 227 char 1',
                                     'CircuitContext',
                                     contextOrig_0)
        }
        if (!(id_0.buffer instanceof ArrayBuffer && id_0.BYTES_PER_ELEMENT === 1 && id_0.length === 32)) {
          __compactRuntime.typeError('expire',
                                     'argument 1 (argument 2 as invoked from Typescript)',
                                     'habit_stake_dev.compact line 227 char 1',
                                     'Bytes<32>',
                                     id_0)
        }
        if (!(typeof(k_0) === 'bigint' && k_0 >= 0n && k_0 <= 255n)) {
          __compactRuntime.typeError('expire',
                                     'argument 2 (argument 3 as invoked from Typescript)',
                                     'habit_stake_dev.compact line 227 char 1',
                                     'Uint<0..256>',
                                     k_0)
        }
        const context = __compactRuntime.copyCircuitContext(contextOrig_0);
        const partialProofData = {
          input: {
            value: _descriptor_0.toValue(id_0).concat(_descriptor_1.toValue(k_0)),
            alignment: _descriptor_0.alignment().concat(_descriptor_1.alignment())
          },
          output: undefined,
          publicTranscript: [],
          privateTranscriptOutputs: []
        };
        const result_0 = await this._expire_0(context,
                                              partialProofData,
                                              id_0,
                                              k_0);
        partialProofData.output = { value: [], alignment: [] };
        __compactRuntime.finalizeCallProofData(context, partialProofData);
        return { result: result_0, context: context, gasCost: context.callContext.currentGasCost };
      }
    };
    this.impureCircuits = {
      stake: this.circuits.stake,
      settle: this.circuits.settle,
      expire: this.circuits.expire
    };
    this.provableCircuits = {
      stake: this.circuits.stake,
      settle: this.circuits.settle,
      expire: this.circuits.expire
    };
  }
  async initialState(...args_0) {
    if (args_0.length !== 1) {
      throw new __compactRuntime.CompactError(`Contract state constructor: expected 1 argument (as invoked from Typescript), received ${args_0.length}`);
    }
    const constructorContext_0 = args_0[0];
    if (typeof(constructorContext_0) !== 'object') {
      throw new __compactRuntime.CompactError(`Contract state constructor: expected 'constructorContext' in argument 1 (as invoked from Typescript) to be an object`);
    }
    if (!('initialPrivateState' in constructorContext_0)) {
      throw new __compactRuntime.CompactError(`Contract state constructor: expected 'initialPrivateState' in argument 1 (as invoked from Typescript)`);
    }
    if (!('initialZswapLocalState' in constructorContext_0)) {
      throw new __compactRuntime.CompactError(`Contract state constructor: expected 'initialZswapLocalState' in argument 1 (as invoked from Typescript)`);
    }
    if (typeof(constructorContext_0.initialZswapLocalState) !== 'object') {
      throw new __compactRuntime.CompactError(`Contract state constructor: expected 'initialZswapLocalState' in argument 1 (as invoked from Typescript) to be an object`);
    }
    const state_0 = new __compactRuntime.ContractState();
    let stateValue_0 = __compactRuntime.StateValue.newArray();
    stateValue_0 = stateValue_0.arrayPush(__compactRuntime.StateValue.newNull());
    stateValue_0 = stateValue_0.arrayPush(__compactRuntime.StateValue.newNull());
    state_0.data = new __compactRuntime.ChargedState(stateValue_0);
    state_0.setOperation('stake', new __compactRuntime.ContractOperation());
    state_0.setOperation('settle', new __compactRuntime.ContractOperation());
    state_0.setOperation('expire', new __compactRuntime.ContractOperation());
    const context = __compactRuntime.createCircuitContext({circuitId: 'constructor', contractAddress: __compactRuntime.dummyContractAddress(), coinPublicKeyOrZswapState: constructorContext_0.initialZswapLocalState.coinPublicKey, contractState: state_0.data, privateState: constructorContext_0.initialPrivateState});
    const partialProofData = {
      input: { value: [], alignment: [] },
      output: undefined,
      publicTranscript: [],
      privateTranscriptOutputs: []
    };
    __compactRuntime.queryLedgerState(context,
                                      partialProofData,
                                      [
                                       { push: { storage: false,
                                                 value: __compactRuntime.StateValue.newCell({ value: _descriptor_1.toValue(0n),
                                                                                              alignment: _descriptor_1.alignment() }).encode() } },
                                       { push: { storage: true,
                                                 value: __compactRuntime.StateValue.newMap(
                                                          new __compactRuntime.StateMap()
                                                        ).encode() } },
                                       { ins: { cached: false, n: 1 } }]);
    __compactRuntime.queryLedgerState(context,
                                      partialProofData,
                                      [
                                       { push: { storage: false,
                                                 value: __compactRuntime.StateValue.newCell({ value: _descriptor_1.toValue(1n),
                                                                                              alignment: _descriptor_1.alignment() }).encode() } },
                                       { push: { storage: true,
                                                 value: __compactRuntime.StateValue.newMap(
                                                          new __compactRuntime.StateMap()
                                                        ).encode() } },
                                       { ins: { cached: false, n: 1 } }]);
    state_0.data = new __compactRuntime.ChargedState(context.callContext.currentQueryContext.state.state);
    return {
      currentContractState: state_0,
      currentPrivateState: context.callContext.currentPrivateState,
      currentZswapLocalState: context.callContext.currentZswapLocalState
    }
  }
  _left_0(value_0) {
    return { is_left: true, left: value_0, right: new Uint8Array(32) };
  }
  _right_0(value_0) {
    return { is_left: false, left: { bytes: new Uint8Array(32) }, right: value_0 };
  }
  _nativeToken_0() {
    return new Uint8Array([0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]);
  }
  async _blockTimeLt_0(context, partialProofData, time_0) {
    return _descriptor_4.fromValue(__compactRuntime.queryLedgerState(context,
                                                                     partialProofData,
                                                                     [
                                                                      { dup: { n: 2 } },
                                                                      { idx: { cached: true,
                                                                               pushPath: false,
                                                                               path: [
                                                                                      { tag: 'value',
                                                                                        value: { value: _descriptor_1.toValue(2n),
                                                                                                 alignment: _descriptor_1.alignment() } }] } },
                                                                      { push: { storage: false,
                                                                                value: __compactRuntime.StateValue.newCell({ value: _descriptor_3.toValue(time_0),
                                                                                                                             alignment: _descriptor_3.alignment() }).encode() } },
                                                                      'lt',
                                                                      { popeq: { cached: true,
                                                                                 result: undefined } }]).value);
  }
  async _blockTimeGte_0(context, partialProofData, time_0) {
    return !await this._blockTimeLt_0(context, partialProofData, time_0);
  }
  async _sendUnshielded_0(context,
                          partialProofData,
                          color_0,
                          amount_0,
                          recipient_0)
  {
    const tmp_0 = this._left_0(color_0);
    __compactRuntime.queryLedgerState(context,
                                      partialProofData,
                                      [
                                       { swap: { n: 0 } },
                                       { idx: { cached: true,
                                                pushPath: true,
                                                path: [
                                                       { tag: 'value',
                                                         value: { value: _descriptor_1.toValue(7n),
                                                                  alignment: _descriptor_1.alignment() } }] } },
                                       { push: { storage: false,
                                                 value: __compactRuntime.StateValue.newCell({ value: _descriptor_11.toValue(tmp_0),
                                                                                              alignment: _descriptor_11.alignment() }).encode() } },
                                       { dup: { n: 1 } },
                                       { dup: { n: 1 } },
                                       'member',
                                       { push: { storage: false,
                                                 value: __compactRuntime.StateValue.newCell({ value: _descriptor_10.toValue(amount_0),
                                                                                              alignment: _descriptor_10.alignment() }).encode() } },
                                       { swap: { n: 0 } },
                                       'neg',
                                       { branch: { skip: 4 } },
                                       { dup: { n: 2 } },
                                       { dup: { n: 2 } },
                                       { idx: { cached: true,
                                                pushPath: false,
                                                path: [ { tag: 'stack' }] } },
                                       'add',
                                       { ins: { cached: true, n: 2 } },
                                       { swap: { n: 0 } }]);
    const tmp_1 = this._left_0(color_0);
    __compactRuntime.queryLedgerState(context,
                                      partialProofData,
                                      [
                                       { swap: { n: 0 } },
                                       { idx: { cached: true,
                                                pushPath: true,
                                                path: [
                                                       { tag: 'value',
                                                         value: { value: _descriptor_1.toValue(8n),
                                                                  alignment: _descriptor_1.alignment() } }] } },
                                       { push: { storage: false,
                                                 value: __compactRuntime.StateValue.newCell(__compactRuntime.alignedConcat(
                                                                                              { value: _descriptor_11.toValue(tmp_1),
                                                                                                alignment: _descriptor_11.alignment() },
                                                                                              { value: _descriptor_14.toValue(recipient_0),
                                                                                                alignment: _descriptor_14.alignment() }
                                                                                            )).encode() } },
                                       { dup: { n: 1 } },
                                       { dup: { n: 1 } },
                                       'member',
                                       { push: { storage: false,
                                                 value: __compactRuntime.StateValue.newCell({ value: _descriptor_10.toValue(amount_0),
                                                                                              alignment: _descriptor_10.alignment() }).encode() } },
                                       { swap: { n: 0 } },
                                       'neg',
                                       { branch: { skip: 4 } },
                                       { dup: { n: 2 } },
                                       { dup: { n: 2 } },
                                       { idx: { cached: true,
                                                pushPath: false,
                                                path: [ { tag: 'stack' }] } },
                                       'add',
                                       { ins: { cached: true, n: 2 } },
                                       { swap: { n: 0 } }]);
    if (recipient_0.is_left
        &&
        this._equal_0(recipient_0.left.bytes,
                      _descriptor_13.fromValue(__compactRuntime.queryLedgerState(context,
                                                                                 partialProofData,
                                                                                 [
                                                                                  { dup: { n: 2 } },
                                                                                  { idx: { cached: true,
                                                                                           pushPath: false,
                                                                                           path: [
                                                                                                  { tag: 'value',
                                                                                                    value: { value: _descriptor_1.toValue(0n),
                                                                                                             alignment: _descriptor_1.alignment() } }] } },
                                                                                  { popeq: { cached: true,
                                                                                             result: undefined } }]).value).bytes))
    {
      const tmp_2 = this._left_0(color_0);
      __compactRuntime.queryLedgerState(context,
                                        partialProofData,
                                        [
                                         { swap: { n: 0 } },
                                         { idx: { cached: true,
                                                  pushPath: true,
                                                  path: [
                                                         { tag: 'value',
                                                           value: { value: _descriptor_1.toValue(6n),
                                                                    alignment: _descriptor_1.alignment() } }] } },
                                         { push: { storage: false,
                                                   value: __compactRuntime.StateValue.newCell({ value: _descriptor_11.toValue(tmp_2),
                                                                                                alignment: _descriptor_11.alignment() }).encode() } },
                                         { dup: { n: 1 } },
                                         { dup: { n: 1 } },
                                         'member',
                                         { push: { storage: false,
                                                   value: __compactRuntime.StateValue.newCell({ value: _descriptor_10.toValue(amount_0),
                                                                                                alignment: _descriptor_10.alignment() }).encode() } },
                                         { swap: { n: 0 } },
                                         'neg',
                                         { branch: { skip: 4 } },
                                         { dup: { n: 2 } },
                                         { dup: { n: 2 } },
                                         { idx: { cached: true,
                                                  pushPath: false,
                                                  path: [ { tag: 'stack' }] } },
                                         'add',
                                         { ins: { cached: true, n: 2 } },
                                         { swap: { n: 0 } }]);
    }
    return [];
  }
  async _receiveUnshielded_0(context, partialProofData, color_0, amount_0) {
    const tmp_0 = this._left_0(color_0);
    __compactRuntime.queryLedgerState(context,
                                      partialProofData,
                                      [
                                       { swap: { n: 0 } },
                                       { idx: { cached: true,
                                                pushPath: true,
                                                path: [
                                                       { tag: 'value',
                                                         value: { value: _descriptor_1.toValue(6n),
                                                                  alignment: _descriptor_1.alignment() } }] } },
                                       { push: { storage: false,
                                                 value: __compactRuntime.StateValue.newCell({ value: _descriptor_11.toValue(tmp_0),
                                                                                              alignment: _descriptor_11.alignment() }).encode() } },
                                       { dup: { n: 1 } },
                                       { dup: { n: 1 } },
                                       'member',
                                       { push: { storage: false,
                                                 value: __compactRuntime.StateValue.newCell({ value: _descriptor_10.toValue(amount_0),
                                                                                              alignment: _descriptor_10.alignment() }).encode() } },
                                       { swap: { n: 0 } },
                                       'neg',
                                       { branch: { skip: 4 } },
                                       { dup: { n: 2 } },
                                       { dup: { n: 2 } },
                                       { idx: { cached: true,
                                                pushPath: false,
                                                path: [ { tag: 'stack' }] } },
                                       'add',
                                       { ins: { cached: true, n: 2 } },
                                       { swap: { n: 0 } }]);
    return [];
  }
  _persistentHash_0(value_0) {
    const result_0 = __compactRuntime.persistentHash(_descriptor_12, value_0);
    return result_0;
  }
  _referee_secret_0(context, partialProofData) {
    const witnessContext_0 = __compactRuntime.createWitnessContext(ledger(context.callContext.currentQueryContext.state), context.callContext.currentPrivateState, context.callContext.currentQueryContext.address);
    const [nextPrivateState_0, result_0] = this.witnesses.referee_secret(witnessContext_0);
    context.callContext.currentPrivateState = nextPrivateState_0;
    if (!(result_0.buffer instanceof ArrayBuffer && result_0.BYTES_PER_ELEMENT === 1 && result_0.length === 32)) {
      __compactRuntime.typeError('referee_secret',
                                 'return value',
                                 'habit_stake_dev.compact line 87 char 1',
                                 'Bytes<32>',
                                 result_0)
    }
    partialProofData.privateTranscriptOutputs.push({
      value: _descriptor_0.toValue(result_0),
      alignment: _descriptor_0.alignment()
    });
    return result_0;
  }
  _WEEK_SECS_0() { return 180n; }
  _MAX_WEEKS_0() { return 52n; }
  _MIN_GRACE_SECS_0() { return 240n; }
  _MAX_GRACE_SECS_0() { return 1209600n; }
  _MAX_LEAD_SECS_0() { return 4838400n; }
  _MAX_START_0() { return 1099511627776n; }
  _referee_id_0(secret_0) {
    return this._persistentHash_0([new Uint8Array([109, 101, 116, 105, 115, 58, 115, 116, 97, 107, 101, 58, 114, 101, 102, 101, 114, 101, 101, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]),
                                   secret_0]);
  }
  _total_of_0(per_week_0, weeks_0) { return per_week_0 * weeks_0; }
  _week_end_0(s_0, k_0) {
    return ((t1) => {
             if (t1 > 18446744073709551615n) {
               throw new __compactRuntime.CompactError('habit_stake_dev.compact line 129 char 10: cast from Field or Uint value to smaller Uint value failed: ' + t1 + ' is greater than 18446744073709551615');
             }
             return t1;
           })(s_0.start + (k_0 + 1n) * this._WEEK_SECS_0());
  }
  _grace_end_0(s_0, k_0) {
    return ((t1) => {
             if (t1 > 18446744073709551615n) {
               throw new __compactRuntime.CompactError('habit_stake_dev.compact line 134 char 10: cast from Field or Uint value to smaller Uint value failed: ' + t1 + ' is greater than 18446744073709551615');
             }
             return t1;
           })(this._week_end_0(s_0, k_0) + s_0.grace);
  }
  _is_zero_0(x_0) { return this._equal_1(x_0, new Uint8Array(32)); }
  async _open_week_0(context, partialProofData, id_0, k_0) {
    __compactRuntime.assert(_descriptor_4.fromValue(__compactRuntime.queryLedgerState(context,
                                                                                      partialProofData,
                                                                                      [
                                                                                       { dup: { n: 0 } },
                                                                                       { idx: { cached: false,
                                                                                                pushPath: false,
                                                                                                path: [
                                                                                                       { tag: 'value',
                                                                                                         value: { value: _descriptor_1.toValue(0n),
                                                                                                                  alignment: _descriptor_1.alignment() } }] } },
                                                                                       { push: { storage: false,
                                                                                                 value: __compactRuntime.StateValue.newCell({ value: _descriptor_0.toValue(id_0),
                                                                                                                                              alignment: _descriptor_0.alignment() }).encode() } },
                                                                                       'member',
                                                                                       { popeq: { cached: true,
                                                                                                  result: undefined } }]).value),
                            'no such stake');
    const s_0 = _descriptor_9.fromValue(__compactRuntime.queryLedgerState(context,
                                                                          partialProofData,
                                                                          [
                                                                           { dup: { n: 0 } },
                                                                           { idx: { cached: false,
                                                                                    pushPath: false,
                                                                                    path: [
                                                                                           { tag: 'value',
                                                                                             value: { value: _descriptor_1.toValue(0n),
                                                                                                      alignment: _descriptor_1.alignment() } }] } },
                                                                           { idx: { cached: false,
                                                                                    pushPath: false,
                                                                                    path: [
                                                                                           { tag: 'value',
                                                                                             value: { value: _descriptor_0.toValue(id_0),
                                                                                                      alignment: _descriptor_0.alignment() } }] } },
                                                                           { popeq: { cached: false,
                                                                                      result: undefined } }]).value);
    __compactRuntime.assert(k_0 < s_0.weeks, 'no such week');
    __compactRuntime.assert(!_descriptor_4.fromValue(__compactRuntime.queryLedgerState(context,
                                                                                       partialProofData,
                                                                                       [
                                                                                        { dup: { n: 0 } },
                                                                                        { idx: { cached: false,
                                                                                                 pushPath: false,
                                                                                                 path: [
                                                                                                        { tag: 'value',
                                                                                                          value: { value: _descriptor_1.toValue(1n),
                                                                                                                   alignment: _descriptor_1.alignment() } },
                                                                                                        { tag: 'value',
                                                                                                          value: { value: _descriptor_0.toValue(id_0),
                                                                                                                   alignment: _descriptor_0.alignment() } }] } },
                                                                                        { push: { storage: false,
                                                                                                  value: __compactRuntime.StateValue.newCell({ value: _descriptor_1.toValue(k_0),
                                                                                                                                               alignment: _descriptor_1.alignment() }).encode() } },
                                                                                        'member',
                                                                                        { popeq: { cached: true,
                                                                                                   result: undefined } }]).value),
                            'week already settled');
    return s_0;
  }
  async _pay_week_0(context, partialProofData, id_0, s_0, k_0, met_0, outcome_0)
  {
    __compactRuntime.queryLedgerState(context,
                                      partialProofData,
                                      [
                                       { idx: { cached: false,
                                                pushPath: true,
                                                path: [
                                                       { tag: 'value',
                                                         value: { value: _descriptor_1.toValue(1n),
                                                                  alignment: _descriptor_1.alignment() } },
                                                       { tag: 'value',
                                                         value: { value: _descriptor_0.toValue(id_0),
                                                                  alignment: _descriptor_0.alignment() } }] } },
                                       { push: { storage: false,
                                                 value: __compactRuntime.StateValue.newCell({ value: _descriptor_1.toValue(k_0),
                                                                                              alignment: _descriptor_1.alignment() }).encode() } },
                                       { push: { storage: true,
                                                 value: __compactRuntime.StateValue.newCell({ value: _descriptor_2.toValue(outcome_0),
                                                                                              alignment: _descriptor_2.alignment() }).encode() } },
                                       { ins: { cached: false, n: 1 } },
                                       { ins: { cached: true, n: 2 } }]);
    if (met_0) {
      await this._sendUnshielded_0(context,
                                   partialProofData,
                                   this._nativeToken_0(),
                                   s_0.per_week,
                                   this._right_0(s_0.staker));
    } else {
      if (s_0.forfeit === 0) {
        await this._sendUnshielded_0(context,
                                     partialProofData,
                                     this._nativeToken_0(),
                                     s_0.per_week,
                                     this._right_0(s_0.forfeit_to));
      }
    }
    return [];
  }
  async _stake_0(context,
                 partialProofData,
                 id_0,
                 staker_0,
                 referee_0,
                 mode_0,
                 forfeit_0,
                 forfeit_to_0,
                 per_week_0,
                 start_0,
                 weeks_0,
                 grace_0)
  {
    const i_0 = id_0;
    const s_0 = { staker: staker_0,
                  referee: referee_0,
                  mode: mode_0,
                  forfeit: forfeit_0,
                  forfeit_to: forfeit_to_0,
                  per_week: per_week_0,
                  start: start_0,
                  weeks: weeks_0,
                  grace: grace_0 };
    __compactRuntime.assert(!this._is_zero_0(i_0), 'zero stake id');
    __compactRuntime.assert(!_descriptor_4.fromValue(__compactRuntime.queryLedgerState(context,
                                                                                       partialProofData,
                                                                                       [
                                                                                        { dup: { n: 0 } },
                                                                                        { idx: { cached: false,
                                                                                                 pushPath: false,
                                                                                                 path: [
                                                                                                        { tag: 'value',
                                                                                                          value: { value: _descriptor_1.toValue(0n),
                                                                                                                   alignment: _descriptor_1.alignment() } }] } },
                                                                                        { push: { storage: false,
                                                                                                  value: __compactRuntime.StateValue.newCell({ value: _descriptor_0.toValue(i_0),
                                                                                                                                               alignment: _descriptor_0.alignment() }).encode() } },
                                                                                        'member',
                                                                                        { popeq: { cached: true,
                                                                                                   result: undefined } }]).value),
                            'stake id taken');
    __compactRuntime.assert(s_0.mode === 0, 'self-settle mode not available');
    __compactRuntime.assert(!this._is_zero_0(s_0.referee), 'zero referee');
    __compactRuntime.assert(!this._is_zero_0(s_0.staker.bytes),
                            'zero staker address');
    __compactRuntime.assert(s_0.forfeit === 1
                            ||
                            !this._is_zero_0(s_0.forfeit_to.bytes),
                            'zero forfeit address');
    __compactRuntime.assert(s_0.forfeit === 0
                            ||
                            this._is_zero_0(s_0.forfeit_to.bytes),
                            'forfeit address given with lock');
    let t_0;
    __compactRuntime.assert((t_0 = s_0.per_week, t_0 > 0n), 'zero amount');
    let t_1, t_2;
    __compactRuntime.assert((t_2 = s_0.weeks, t_2 >= 1n)
                            &&
                            (t_1 = s_0.weeks, t_1 <= this._MAX_WEEKS_0()),
                            'weeks must be 1..52');
    let t_3, t_4;
    __compactRuntime.assert((t_4 = s_0.grace, t_4 >= this._MIN_GRACE_SECS_0())
                            &&
                            (t_3 = s_0.grace, t_3 <= this._MAX_GRACE_SECS_0()),
                            'grace out of range');
    let t_5, t_6;
    __compactRuntime.assert((t_6 = s_0.start, t_6 >= this._MAX_LEAD_SECS_0())
                            &&
                            (t_5 = s_0.start, t_5 <= this._MAX_START_0()),
                            'start out of range');
    let t_7, t_8;
    __compactRuntime.assert(await this._blockTimeGte_0(context,
                                                       partialProofData,
                                                       (t_7 = s_0.start,
                                                        (t_8 = this._MAX_LEAD_SECS_0(),
                                                         (__compactRuntime.assert(t_7
                                                                                  >=
                                                                                  t_8,
                                                                                  'result of subtraction would be negative'),
                                                          t_7 - t_8)))),
                            'start too far ahead');
    __compactRuntime.assert(await this._blockTimeLt_0(context,
                                                      partialProofData,
                                                      this._week_end_0(s_0, 0n)),
                            'first week already over');
    __compactRuntime.queryLedgerState(context,
                                      partialProofData,
                                      [
                                       { idx: { cached: false,
                                                pushPath: true,
                                                path: [
                                                       { tag: 'value',
                                                         value: { value: _descriptor_1.toValue(0n),
                                                                  alignment: _descriptor_1.alignment() } }] } },
                                       { push: { storage: false,
                                                 value: __compactRuntime.StateValue.newCell({ value: _descriptor_0.toValue(i_0),
                                                                                              alignment: _descriptor_0.alignment() }).encode() } },
                                       { push: { storage: true,
                                                 value: __compactRuntime.StateValue.newCell({ value: _descriptor_9.toValue(s_0),
                                                                                              alignment: _descriptor_9.alignment() }).encode() } },
                                       { ins: { cached: false, n: 1 } },
                                       { ins: { cached: true, n: 1 } }]);
    __compactRuntime.queryLedgerState(context,
                                      partialProofData,
                                      [
                                       { idx: { cached: false,
                                                pushPath: true,
                                                path: [
                                                       { tag: 'value',
                                                         value: { value: _descriptor_1.toValue(1n),
                                                                  alignment: _descriptor_1.alignment() } }] } },
                                       { push: { storage: false,
                                                 value: __compactRuntime.StateValue.newCell({ value: _descriptor_0.toValue(i_0),
                                                                                              alignment: _descriptor_0.alignment() }).encode() } },
                                       { push: { storage: true,
                                                 value: __compactRuntime.StateValue.newMap(
                                                          new __compactRuntime.StateMap()
                                                        ).encode() } },
                                       { ins: { cached: false, n: 1 } },
                                       { ins: { cached: true, n: 1 } }]);
    await this._receiveUnshielded_0(context,
                                    partialProofData,
                                    this._nativeToken_0(),
                                    this._total_of_0(s_0.per_week, s_0.weeks));
    return [];
  }
  async _settle_0(context, partialProofData, id_0, k_0, met_0) {
    const i_0 = id_0;
    const w_0 = k_0;
    const m_0 = met_0;
    const s_0 = await this._open_week_0(context, partialProofData, i_0, w_0);
    __compactRuntime.assert(s_0.mode === 0, 'not a referee stake');
    __compactRuntime.assert(this._equal_2(this._referee_id_0(this._referee_secret_0(context,
                                                                                    partialProofData)),
                                          s_0.referee),
                            'not the referee');
    __compactRuntime.assert(await this._blockTimeGte_0(context,
                                                       partialProofData,
                                                       this._week_end_0(s_0, w_0)),
                            'week not over');
    __compactRuntime.assert(await this._blockTimeLt_0(context,
                                                      partialProofData,
                                                      this._grace_end_0(s_0, w_0)),
                            'grace period over');
    await this._pay_week_0(context,
                           partialProofData,
                           i_0,
                           s_0,
                           w_0,
                           m_0,
                           m_0 ? 0 : 1);
    return [];
  }
  async _expire_0(context, partialProofData, id_0, k_0) {
    const i_0 = id_0;
    const w_0 = k_0;
    const s_0 = await this._open_week_0(context, partialProofData, i_0, w_0);
    __compactRuntime.assert(await this._blockTimeGte_0(context,
                                                       partialProofData,
                                                       this._grace_end_0(s_0,
                                                                         w_0)),
                            'grace period not over');
    await this._pay_week_0(context,
                           partialProofData,
                           i_0,
                           s_0,
                           w_0,
                           s_0.mode === 0,
                           2);
    return [];
  }
  _equal_0(x0, y0) {
    if (!x0.every((x, i) => y0[i] === x)) { return false; }
    return true;
  }
  _equal_1(x0, y0) {
    if (!x0.every((x, i) => y0[i] === x)) { return false; }
    return true;
  }
  _equal_2(x0, y0) {
    if (!x0.every((x, i) => y0[i] === x)) { return false; }
    return true;
  }
}
export function ledger(stateOrChargedState) {
  const state = stateOrChargedState instanceof __compactRuntime.StateValue ? stateOrChargedState : stateOrChargedState.state;
  const chargedState = stateOrChargedState instanceof __compactRuntime.StateValue ? new __compactRuntime.ChargedState(stateOrChargedState) : stateOrChargedState;
  const context = {
    callContext: { currentQueryContext: new __compactRuntime.QueryContext(chargedState, __compactRuntime.dummyContractAddress()), currentGasCost: __compactRuntime.emptyRunningCost() },
    costModel: __compactRuntime.CostModel.initialCostModel()
  };
  const partialProofData = {
    input: { value: [], alignment: [] },
    output: undefined,
    publicTranscript: [],
    privateTranscriptOutputs: []
  };
  return {
    stakes: {
      isEmpty(...args_0) {
        if (args_0.length !== 0) {
          throw new __compactRuntime.CompactError(`isEmpty: expected 0 arguments, received ${args_0.length}`);
        }
        return _descriptor_4.fromValue(__compactRuntime.queryLedgerState(context,
                                                                         partialProofData,
                                                                         [
                                                                          { dup: { n: 0 } },
                                                                          { idx: { cached: false,
                                                                                   pushPath: false,
                                                                                   path: [
                                                                                          { tag: 'value',
                                                                                            value: { value: _descriptor_1.toValue(0n),
                                                                                                     alignment: _descriptor_1.alignment() } }] } },
                                                                          'size',
                                                                          { push: { storage: false,
                                                                                    value: __compactRuntime.StateValue.newCell({ value: _descriptor_3.toValue(0n),
                                                                                                                                 alignment: _descriptor_3.alignment() }).encode() } },
                                                                          'eq',
                                                                          { popeq: { cached: true,
                                                                                     result: undefined } }]).value);
      },
      size(...args_0) {
        if (args_0.length !== 0) {
          throw new __compactRuntime.CompactError(`size: expected 0 arguments, received ${args_0.length}`);
        }
        return _descriptor_3.fromValue(__compactRuntime.queryLedgerState(context,
                                                                         partialProofData,
                                                                         [
                                                                          { dup: { n: 0 } },
                                                                          { idx: { cached: false,
                                                                                   pushPath: false,
                                                                                   path: [
                                                                                          { tag: 'value',
                                                                                            value: { value: _descriptor_1.toValue(0n),
                                                                                                     alignment: _descriptor_1.alignment() } }] } },
                                                                          'size',
                                                                          { popeq: { cached: true,
                                                                                     result: undefined } }]).value);
      },
      member(...args_0) {
        if (args_0.length !== 1) {
          throw new __compactRuntime.CompactError(`member: expected 1 argument, received ${args_0.length}`);
        }
        const key_0 = args_0[0];
        if (!(key_0.buffer instanceof ArrayBuffer && key_0.BYTES_PER_ELEMENT === 1 && key_0.length === 32)) {
          __compactRuntime.typeError('member',
                                     'argument 1',
                                     'habit_stake_dev.compact line 81 char 1',
                                     'Bytes<32>',
                                     key_0)
        }
        return _descriptor_4.fromValue(__compactRuntime.queryLedgerState(context,
                                                                         partialProofData,
                                                                         [
                                                                          { dup: { n: 0 } },
                                                                          { idx: { cached: false,
                                                                                   pushPath: false,
                                                                                   path: [
                                                                                          { tag: 'value',
                                                                                            value: { value: _descriptor_1.toValue(0n),
                                                                                                     alignment: _descriptor_1.alignment() } }] } },
                                                                          { push: { storage: false,
                                                                                    value: __compactRuntime.StateValue.newCell({ value: _descriptor_0.toValue(key_0),
                                                                                                                                 alignment: _descriptor_0.alignment() }).encode() } },
                                                                          'member',
                                                                          { popeq: { cached: true,
                                                                                     result: undefined } }]).value);
      },
      lookup(...args_0) {
        if (args_0.length !== 1) {
          throw new __compactRuntime.CompactError(`lookup: expected 1 argument, received ${args_0.length}`);
        }
        const key_0 = args_0[0];
        if (!(key_0.buffer instanceof ArrayBuffer && key_0.BYTES_PER_ELEMENT === 1 && key_0.length === 32)) {
          __compactRuntime.typeError('lookup',
                                     'argument 1',
                                     'habit_stake_dev.compact line 81 char 1',
                                     'Bytes<32>',
                                     key_0)
        }
        return _descriptor_9.fromValue(__compactRuntime.queryLedgerState(context,
                                                                         partialProofData,
                                                                         [
                                                                          { dup: { n: 0 } },
                                                                          { idx: { cached: false,
                                                                                   pushPath: false,
                                                                                   path: [
                                                                                          { tag: 'value',
                                                                                            value: { value: _descriptor_1.toValue(0n),
                                                                                                     alignment: _descriptor_1.alignment() } }] } },
                                                                          { idx: { cached: false,
                                                                                   pushPath: false,
                                                                                   path: [
                                                                                          { tag: 'value',
                                                                                            value: { value: _descriptor_0.toValue(key_0),
                                                                                                     alignment: _descriptor_0.alignment() } }] } },
                                                                          { popeq: { cached: false,
                                                                                     result: undefined } }]).value);
      },
      [Symbol.iterator](...args_0) {
        if (args_0.length !== 0) {
          throw new __compactRuntime.CompactError(`iter: expected 0 arguments, received ${args_0.length}`);
        }
        const self_0 = state.asArray()[0];
        return self_0.asMap().keys().map(  (key) => {    const value = self_0.asMap().get(key).asCell();    return [      _descriptor_0.fromValue(key.value),      _descriptor_9.fromValue(value.value)    ];  })[Symbol.iterator]();
      }
    },
    outcomes: {
      isEmpty(...args_0) {
        if (args_0.length !== 0) {
          throw new __compactRuntime.CompactError(`isEmpty: expected 0 arguments, received ${args_0.length}`);
        }
        return _descriptor_4.fromValue(__compactRuntime.queryLedgerState(context,
                                                                         partialProofData,
                                                                         [
                                                                          { dup: { n: 0 } },
                                                                          { idx: { cached: false,
                                                                                   pushPath: false,
                                                                                   path: [
                                                                                          { tag: 'value',
                                                                                            value: { value: _descriptor_1.toValue(1n),
                                                                                                     alignment: _descriptor_1.alignment() } }] } },
                                                                          'size',
                                                                          { push: { storage: false,
                                                                                    value: __compactRuntime.StateValue.newCell({ value: _descriptor_3.toValue(0n),
                                                                                                                                 alignment: _descriptor_3.alignment() }).encode() } },
                                                                          'eq',
                                                                          { popeq: { cached: true,
                                                                                     result: undefined } }]).value);
      },
      size(...args_0) {
        if (args_0.length !== 0) {
          throw new __compactRuntime.CompactError(`size: expected 0 arguments, received ${args_0.length}`);
        }
        return _descriptor_3.fromValue(__compactRuntime.queryLedgerState(context,
                                                                         partialProofData,
                                                                         [
                                                                          { dup: { n: 0 } },
                                                                          { idx: { cached: false,
                                                                                   pushPath: false,
                                                                                   path: [
                                                                                          { tag: 'value',
                                                                                            value: { value: _descriptor_1.toValue(1n),
                                                                                                     alignment: _descriptor_1.alignment() } }] } },
                                                                          'size',
                                                                          { popeq: { cached: true,
                                                                                     result: undefined } }]).value);
      },
      member(...args_0) {
        if (args_0.length !== 1) {
          throw new __compactRuntime.CompactError(`member: expected 1 argument, received ${args_0.length}`);
        }
        const key_0 = args_0[0];
        if (!(key_0.buffer instanceof ArrayBuffer && key_0.BYTES_PER_ELEMENT === 1 && key_0.length === 32)) {
          __compactRuntime.typeError('member',
                                     'argument 1',
                                     'habit_stake_dev.compact line 84 char 1',
                                     'Bytes<32>',
                                     key_0)
        }
        return _descriptor_4.fromValue(__compactRuntime.queryLedgerState(context,
                                                                         partialProofData,
                                                                         [
                                                                          { dup: { n: 0 } },
                                                                          { idx: { cached: false,
                                                                                   pushPath: false,
                                                                                   path: [
                                                                                          { tag: 'value',
                                                                                            value: { value: _descriptor_1.toValue(1n),
                                                                                                     alignment: _descriptor_1.alignment() } }] } },
                                                                          { push: { storage: false,
                                                                                    value: __compactRuntime.StateValue.newCell({ value: _descriptor_0.toValue(key_0),
                                                                                                                                 alignment: _descriptor_0.alignment() }).encode() } },
                                                                          'member',
                                                                          { popeq: { cached: true,
                                                                                     result: undefined } }]).value);
      },
      lookup(...args_0) {
        if (args_0.length !== 1) {
          throw new __compactRuntime.CompactError(`lookup: expected 1 argument, received ${args_0.length}`);
        }
        const key_0 = args_0[0];
        if (!(key_0.buffer instanceof ArrayBuffer && key_0.BYTES_PER_ELEMENT === 1 && key_0.length === 32)) {
          __compactRuntime.typeError('lookup',
                                     'argument 1',
                                     'habit_stake_dev.compact line 84 char 1',
                                     'Bytes<32>',
                                     key_0)
        }
        if (state.asArray()[1].asMap().get({ value: _descriptor_0.toValue(key_0),
                                             alignment: _descriptor_0.alignment() }) === undefined) {
          throw new __compactRuntime.CompactError(`Map value undefined for ${key_0}`);
        }
        return {
          isEmpty(...args_1) {
            if (args_1.length !== 0) {
              throw new __compactRuntime.CompactError(`isEmpty: expected 0 arguments, received ${args_1.length}`);
            }
            return _descriptor_4.fromValue(__compactRuntime.queryLedgerState(context,
                                                                             partialProofData,
                                                                             [
                                                                              { dup: { n: 0 } },
                                                                              { idx: { cached: false,
                                                                                       pushPath: false,
                                                                                       path: [
                                                                                              { tag: 'value',
                                                                                                value: { value: _descriptor_1.toValue(1n),
                                                                                                         alignment: _descriptor_1.alignment() } },
                                                                                              { tag: 'value',
                                                                                                value: { value: _descriptor_0.toValue(key_0),
                                                                                                         alignment: _descriptor_0.alignment() } }] } },
                                                                              'size',
                                                                              { push: { storage: false,
                                                                                        value: __compactRuntime.StateValue.newCell({ value: _descriptor_3.toValue(0n),
                                                                                                                                     alignment: _descriptor_3.alignment() }).encode() } },
                                                                              'eq',
                                                                              { popeq: { cached: true,
                                                                                         result: undefined } }]).value);
          },
          size(...args_1) {
            if (args_1.length !== 0) {
              throw new __compactRuntime.CompactError(`size: expected 0 arguments, received ${args_1.length}`);
            }
            return _descriptor_3.fromValue(__compactRuntime.queryLedgerState(context,
                                                                             partialProofData,
                                                                             [
                                                                              { dup: { n: 0 } },
                                                                              { idx: { cached: false,
                                                                                       pushPath: false,
                                                                                       path: [
                                                                                              { tag: 'value',
                                                                                                value: { value: _descriptor_1.toValue(1n),
                                                                                                         alignment: _descriptor_1.alignment() } },
                                                                                              { tag: 'value',
                                                                                                value: { value: _descriptor_0.toValue(key_0),
                                                                                                         alignment: _descriptor_0.alignment() } }] } },
                                                                              'size',
                                                                              { popeq: { cached: true,
                                                                                         result: undefined } }]).value);
          },
          member(...args_1) {
            if (args_1.length !== 1) {
              throw new __compactRuntime.CompactError(`member: expected 1 argument, received ${args_1.length}`);
            }
            const key_1 = args_1[0];
            if (!(typeof(key_1) === 'bigint' && key_1 >= 0n && key_1 <= 255n)) {
              __compactRuntime.typeError('member',
                                         'argument 1',
                                         'habit_stake_dev.compact line 84 char 40',
                                         'Uint<0..256>',
                                         key_1)
            }
            return _descriptor_4.fromValue(__compactRuntime.queryLedgerState(context,
                                                                             partialProofData,
                                                                             [
                                                                              { dup: { n: 0 } },
                                                                              { idx: { cached: false,
                                                                                       pushPath: false,
                                                                                       path: [
                                                                                              { tag: 'value',
                                                                                                value: { value: _descriptor_1.toValue(1n),
                                                                                                         alignment: _descriptor_1.alignment() } },
                                                                                              { tag: 'value',
                                                                                                value: { value: _descriptor_0.toValue(key_0),
                                                                                                         alignment: _descriptor_0.alignment() } }] } },
                                                                              { push: { storage: false,
                                                                                        value: __compactRuntime.StateValue.newCell({ value: _descriptor_1.toValue(key_1),
                                                                                                                                     alignment: _descriptor_1.alignment() }).encode() } },
                                                                              'member',
                                                                              { popeq: { cached: true,
                                                                                         result: undefined } }]).value);
          },
          lookup(...args_1) {
            if (args_1.length !== 1) {
              throw new __compactRuntime.CompactError(`lookup: expected 1 argument, received ${args_1.length}`);
            }
            const key_1 = args_1[0];
            if (!(typeof(key_1) === 'bigint' && key_1 >= 0n && key_1 <= 255n)) {
              __compactRuntime.typeError('lookup',
                                         'argument 1',
                                         'habit_stake_dev.compact line 84 char 40',
                                         'Uint<0..256>',
                                         key_1)
            }
            return _descriptor_2.fromValue(__compactRuntime.queryLedgerState(context,
                                                                             partialProofData,
                                                                             [
                                                                              { dup: { n: 0 } },
                                                                              { idx: { cached: false,
                                                                                       pushPath: false,
                                                                                       path: [
                                                                                              { tag: 'value',
                                                                                                value: { value: _descriptor_1.toValue(1n),
                                                                                                         alignment: _descriptor_1.alignment() } },
                                                                                              { tag: 'value',
                                                                                                value: { value: _descriptor_0.toValue(key_0),
                                                                                                         alignment: _descriptor_0.alignment() } }] } },
                                                                              { idx: { cached: false,
                                                                                       pushPath: false,
                                                                                       path: [
                                                                                              { tag: 'value',
                                                                                                value: { value: _descriptor_1.toValue(key_1),
                                                                                                         alignment: _descriptor_1.alignment() } }] } },
                                                                              { popeq: { cached: false,
                                                                                         result: undefined } }]).value);
          },
          [Symbol.iterator](...args_1) {
            if (args_1.length !== 0) {
              throw new __compactRuntime.CompactError(`iter: expected 0 arguments, received ${args_1.length}`);
            }
            const self_0 = state.asArray()[1].asMap().get({ value: _descriptor_0.toValue(key_0),
                                                            alignment: _descriptor_0.alignment() });
            return self_0.asMap().keys().map(  (key) => {    const value = self_0.asMap().get(key).asCell();    return [      _descriptor_1.fromValue(key.value),      _descriptor_2.fromValue(value.value)    ];  })[Symbol.iterator]();
          }
        }
      }
    }
  };
}
const _emptyContext = {
  callContext: { currentQueryContext: new __compactRuntime.QueryContext(new __compactRuntime.ContractState().data, __compactRuntime.dummyContractAddress()), currentGasCost: __compactRuntime.emptyRunningCost() }
};
const _dummyContract = new Contract({ referee_secret: (...args) => undefined });
export const pureCircuits = {
  WEEK_SECS: (...args_0) => {
    if (args_0.length !== 0) {
      throw new __compactRuntime.CompactError(`WEEK_SECS: expected 0 arguments (as invoked from Typescript), received ${args_0.length}`);
    }
    return _dummyContract._WEEK_SECS_0();
  },
  MAX_WEEKS: (...args_0) => {
    if (args_0.length !== 0) {
      throw new __compactRuntime.CompactError(`MAX_WEEKS: expected 0 arguments (as invoked from Typescript), received ${args_0.length}`);
    }
    return _dummyContract._MAX_WEEKS_0();
  },
  MIN_GRACE_SECS: (...args_0) => {
    if (args_0.length !== 0) {
      throw new __compactRuntime.CompactError(`MIN_GRACE_SECS: expected 0 arguments (as invoked from Typescript), received ${args_0.length}`);
    }
    return _dummyContract._MIN_GRACE_SECS_0();
  },
  MAX_GRACE_SECS: (...args_0) => {
    if (args_0.length !== 0) {
      throw new __compactRuntime.CompactError(`MAX_GRACE_SECS: expected 0 arguments (as invoked from Typescript), received ${args_0.length}`);
    }
    return _dummyContract._MAX_GRACE_SECS_0();
  },
  MAX_LEAD_SECS: (...args_0) => {
    if (args_0.length !== 0) {
      throw new __compactRuntime.CompactError(`MAX_LEAD_SECS: expected 0 arguments (as invoked from Typescript), received ${args_0.length}`);
    }
    return _dummyContract._MAX_LEAD_SECS_0();
  },
  MAX_START: (...args_0) => {
    if (args_0.length !== 0) {
      throw new __compactRuntime.CompactError(`MAX_START: expected 0 arguments (as invoked from Typescript), received ${args_0.length}`);
    }
    return _dummyContract._MAX_START_0();
  },
  referee_id: (...args_0) => {
    if (args_0.length !== 1) {
      throw new __compactRuntime.CompactError(`referee_id: expected 1 argument (as invoked from Typescript), received ${args_0.length}`);
    }
    const secret_0 = args_0[0];
    if (!(secret_0.buffer instanceof ArrayBuffer && secret_0.BYTES_PER_ELEMENT === 1 && secret_0.length === 32)) {
      __compactRuntime.typeError('referee_id',
                                 'argument 1',
                                 'habit_stake_dev.compact line 118 char 1',
                                 'Bytes<32>',
                                 secret_0)
    }
    return _dummyContract._referee_id_0(secret_0);
  },
  total_of: (...args_0) => {
    if (args_0.length !== 2) {
      throw new __compactRuntime.CompactError(`total_of: expected 2 arguments (as invoked from Typescript), received ${args_0.length}`);
    }
    const per_week_0 = args_0[0];
    const weeks_0 = args_0[1];
    if (!(typeof(per_week_0) === 'bigint' && per_week_0 >= 0n && per_week_0 <= 18446744073709551615n)) {
      __compactRuntime.typeError('total_of',
                                 'argument 1',
                                 'habit_stake_dev.compact line 123 char 1',
                                 'Uint<0..18446744073709551616>',
                                 per_week_0)
    }
    if (!(typeof(weeks_0) === 'bigint' && weeks_0 >= 0n && weeks_0 <= 255n)) {
      __compactRuntime.typeError('total_of',
                                 'argument 2',
                                 'habit_stake_dev.compact line 123 char 1',
                                 'Uint<0..256>',
                                 weeks_0)
    }
    return _dummyContract._total_of_0(per_week_0, weeks_0);
  }
};
export const expectedVk = {
  'expire': 'f4817684dd2fb78e7e6d9831e68d63054487a68ef1d5e7ef98af136b0b809031',
  'settle': 'd2eb54bc6493598e9888ba05c735fd2bc66434408ab0fc1914199d42396edffe',
  'stake': '0eaae95597acad1ee09a0df62bec29de5302a25c4ddef5afbfa7718f9c597c94',
};

export const circuitSignatures = {
  'WEEK_SECS': {pure: true, provable: false, argumentTypes: [], resultType: {tag: 'Uint', maxval: '18446744073709551615'}},
  'MAX_WEEKS': {pure: true, provable: false, argumentTypes: [], resultType: {tag: 'Uint', maxval: '255'}},
  'MIN_GRACE_SECS': {pure: true, provable: false, argumentTypes: [], resultType: {tag: 'Uint', maxval: '4294967295'}},
  'MAX_GRACE_SECS': {pure: true, provable: false, argumentTypes: [], resultType: {tag: 'Uint', maxval: '4294967295'}},
  'MAX_LEAD_SECS': {pure: true, provable: false, argumentTypes: [], resultType: {tag: 'Uint', maxval: '18446744073709551615'}},
  'MAX_START': {pure: true, provable: false, argumentTypes: [], resultType: {tag: 'Uint', maxval: '18446744073709551615'}},
  'referee_id': {pure: true, provable: false, argumentTypes: [{tag: 'Bytes', length: 32}], resultType: {tag: 'Bytes', length: 32}},
  'total_of': {pure: true, provable: false, argumentTypes: [{tag: 'Uint', maxval: '18446744073709551615'}, {tag: 'Uint', maxval: '255'}], resultType: {tag: 'Uint', maxval: '340282366920938463463374607431768211455'}},
  'stake': {pure: false, provable: true, argumentTypes: [{tag: 'Bytes', length: 32}, {tag: 'Struct', name: 'UserAddress', elements: [{name: 'bytes', type: {tag: 'Bytes', length: 32}}]}, {tag: 'Bytes', length: 32}, {tag: 'Enum', name: 'SettleMode', elements: ['referee', 'self_settle']}, {tag: 'Enum', name: 'Forfeit', elements: ['address', 'lock']}, {tag: 'Struct', name: 'UserAddress', elements: [{name: 'bytes', type: {tag: 'Bytes', length: 32}}]}, {tag: 'Uint', maxval: '18446744073709551615'}, {tag: 'Uint', maxval: '18446744073709551615'}, {tag: 'Uint', maxval: '255'}, {tag: 'Uint', maxval: '4294967295'}], resultType: {tag: 'Tuple', types: []}},
  'settle': {pure: false, provable: true, argumentTypes: [{tag: 'Bytes', length: 32}, {tag: 'Uint', maxval: '255'}, {tag: 'Boolean'}], resultType: {tag: 'Tuple', types: []}},
  'expire': {pure: false, provable: true, argumentTypes: [{tag: 'Bytes', length: 32}, {tag: 'Uint', maxval: '255'}], resultType: {tag: 'Tuple', types: []}},
};

export const declaredInterfaces = {};

//# sourceMappingURL=index.js.map
