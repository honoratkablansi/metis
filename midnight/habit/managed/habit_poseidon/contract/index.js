import * as __compactRuntime from '@midnight-ntwrk/compact-runtime';
__compactRuntime.checkRuntimeVersion('0.21.0');

const _descriptor_0 = new __compactRuntime.CompactTypeUnsignedInteger(255n, 1);

const _descriptor_1 = new __compactRuntime.CompactTypeUnsignedInteger(4294967295n, 4);

const _descriptor_2 = new __compactRuntime.CompactTypeBytes(32);

const _descriptor_3 = __compactRuntime.CompactTypeField;

class _MerkleTreeDigest_0 {
  alignment() {
    return _descriptor_3.alignment();
  }
  fromValue(value_0) {
    return {
      field: _descriptor_3.fromValue(value_0)
    }
  }
  toValue(value_0) {
    return _descriptor_3.toValue(value_0.field);
  }
}

const _descriptor_4 = new _MerkleTreeDigest_0();

const _descriptor_5 = __compactRuntime.CompactTypeBoolean;

const _descriptor_6 = new __compactRuntime.CompactTypeUnsignedInteger(18446744073709551615n, 8);

class _WeekOpening_0 {
  alignment() {
    return _descriptor_0.alignment().concat(_descriptor_0.alignment());
  }
  fromValue(value_0) {
    return {
      ticks: _descriptor_0.fromValue(value_0),
      target: _descriptor_0.fromValue(value_0)
    }
  }
  toValue(value_0) {
    return _descriptor_0.toValue(value_0.ticks).concat(_descriptor_0.toValue(value_0.target));
  }
}

const _descriptor_7 = new _WeekOpening_0();

class _MerkleTreePathEntry_0 {
  alignment() {
    return _descriptor_4.alignment().concat(_descriptor_5.alignment());
  }
  fromValue(value_0) {
    return {
      sibling: _descriptor_4.fromValue(value_0),
      goes_left: _descriptor_5.fromValue(value_0)
    }
  }
  toValue(value_0) {
    return _descriptor_4.toValue(value_0.sibling).concat(_descriptor_5.toValue(value_0.goes_left));
  }
}

const _descriptor_8 = new _MerkleTreePathEntry_0();

const _descriptor_9 = new __compactRuntime.CompactTypeVector(20, _descriptor_8);

class _MerkleTreePath_0 {
  alignment() {
    return _descriptor_2.alignment().concat(_descriptor_9.alignment());
  }
  fromValue(value_0) {
    return {
      leaf: _descriptor_2.fromValue(value_0),
      path: _descriptor_9.fromValue(value_0)
    }
  }
  toValue(value_0) {
    return _descriptor_2.toValue(value_0.leaf).concat(_descriptor_9.toValue(value_0.path));
  }
}

const _descriptor_10 = new _MerkleTreePath_0();

class _SealOpening_0 {
  alignment() {
    return _descriptor_2.alignment().concat(_descriptor_0.alignment().concat(_descriptor_0.alignment()));
  }
  fromValue(value_0) {
    return {
      key: _descriptor_2.fromValue(value_0),
      ticks: _descriptor_0.fromValue(value_0),
      target: _descriptor_0.fromValue(value_0)
    }
  }
  toValue(value_0) {
    return _descriptor_2.toValue(value_0.key).concat(_descriptor_0.toValue(value_0.ticks).concat(_descriptor_0.toValue(value_0.target)));
  }
}

const _descriptor_11 = new _SealOpening_0();

const _descriptor_12 = new __compactRuntime.CompactTypeVector(2, _descriptor_3);

class _tuple_0 {
  alignment() {
    return _descriptor_2.alignment().concat(_descriptor_2.alignment().concat(_descriptor_1.alignment().concat(_descriptor_0.alignment().concat(_descriptor_0.alignment()))));
  }
  fromValue(value_0) {
    return [
      _descriptor_2.fromValue(value_0),
      _descriptor_2.fromValue(value_0),
      _descriptor_1.fromValue(value_0),
      _descriptor_0.fromValue(value_0),
      _descriptor_0.fromValue(value_0)
    ]
  }
  toValue(value_0) {
    return _descriptor_2.toValue(value_0[0]).concat(_descriptor_2.toValue(value_0[1]).concat(_descriptor_1.toValue(value_0[2]).concat(_descriptor_0.toValue(value_0[3]).concat(_descriptor_0.toValue(value_0[4])))));
  }
}

const _descriptor_13 = new _tuple_0();

const _descriptor_14 = new __compactRuntime.CompactTypeVector(3, _descriptor_2);

class _Either_0 {
  alignment() {
    return _descriptor_5.alignment().concat(_descriptor_2.alignment().concat(_descriptor_2.alignment()));
  }
  fromValue(value_0) {
    return {
      is_left: _descriptor_5.fromValue(value_0),
      left: _descriptor_2.fromValue(value_0),
      right: _descriptor_2.fromValue(value_0)
    }
  }
  toValue(value_0) {
    return _descriptor_5.toValue(value_0.is_left).concat(_descriptor_2.toValue(value_0.left).concat(_descriptor_2.toValue(value_0.right)));
  }
}

const _descriptor_15 = new _Either_0();

const _descriptor_16 = new __compactRuntime.CompactTypeUnsignedInteger(340282366920938463463374607431768211455n, 16);

class _ContractAddress_0 {
  alignment() {
    return _descriptor_2.alignment();
  }
  fromValue(value_0) {
    return {
      bytes: _descriptor_2.fromValue(value_0)
    }
  }
  toValue(value_0) {
    return _descriptor_2.toValue(value_0.bytes);
  }
}

const _descriptor_17 = new _ContractAddress_0();

class _UserAddress_0 {
  alignment() {
    return _descriptor_2.alignment();
  }
  fromValue(value_0) {
    return {
      bytes: _descriptor_2.fromValue(value_0)
    }
  }
  toValue(value_0) {
    return _descriptor_2.toValue(value_0.bytes);
  }
}

const _descriptor_18 = new _UserAddress_0();

class _Either_1 {
  alignment() {
    return _descriptor_5.alignment().concat(_descriptor_17.alignment().concat(_descriptor_18.alignment()));
  }
  fromValue(value_0) {
    return {
      is_left: _descriptor_5.fromValue(value_0),
      left: _descriptor_17.fromValue(value_0),
      right: _descriptor_18.fromValue(value_0)
    }
  }
  toValue(value_0) {
    return _descriptor_5.toValue(value_0.is_left).concat(_descriptor_17.toValue(value_0.left).concat(_descriptor_18.toValue(value_0.right)));
  }
}

const _descriptor_19 = new _Either_1();

class _Maybe_0 {
  alignment() {
    return _descriptor_5.alignment().concat(_descriptor_19.alignment());
  }
  fromValue(value_0) {
    return {
      is_some: _descriptor_5.fromValue(value_0),
      value: _descriptor_19.fromValue(value_0)
    }
  }
  toValue(value_0) {
    return _descriptor_5.toValue(value_0.is_some).concat(_descriptor_19.toValue(value_0.value));
  }
}

const _descriptor_20 = new _Maybe_0();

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
    if (typeof(witnesses_0.seal_opening) !== 'function') {
      throw new __compactRuntime.CompactError('first (witnesses) argument to Contract constructor does not contain a function-valued field named seal_opening');
    }
    if (typeof(witnesses_0.habit_key) !== 'function') {
      throw new __compactRuntime.CompactError('first (witnesses) argument to Contract constructor does not contain a function-valued field named habit_key');
    }
    if (typeof(witnesses_0.first_day) !== 'function') {
      throw new __compactRuntime.CompactError('first (witnesses) argument to Contract constructor does not contain a function-valued field named first_day');
    }
    if (typeof(witnesses_0.week_opening) !== 'function') {
      throw new __compactRuntime.CompactError('first (witnesses) argument to Contract constructor does not contain a function-valued field named week_opening');
    }
    if (typeof(witnesses_0.week_path) !== 'function') {
      throw new __compactRuntime.CompactError('first (witnesses) argument to Contract constructor does not contain a function-valued field named week_path');
    }
    if (typeof(witnesses_0.streak_root) !== 'function') {
      throw new __compactRuntime.CompactError('first (witnesses) argument to Contract constructor does not contain a function-valued field named streak_root');
    }
    this.witnesses = witnesses_0;
    this.circuits = {
      async leaf_v2(context, ...args_1) {
        return { result: pureCircuits.leaf_v2(...args_1), context };
      },
      async habit_tag(context, ...args_1) {
        return { result: pureCircuits.habit_tag(...args_1), context };
      },
      seal: async (...args_1) => {
        if (args_1.length !== 2) {
          throw new __compactRuntime.CompactError(`seal: expected 2 arguments (as invoked from Typescript), received ${args_1.length}`);
        }
        const contextOrig_0 = args_1[0];
        const day_0 = args_1[1];
        if (!(typeof(contextOrig_0) === 'object' && contextOrig_0.callContext.currentQueryContext != undefined)) {
          __compactRuntime.typeError('seal',
                                     'argument 1 (as invoked from Typescript)',
                                     'habit_poseidon.compact line 83 char 1',
                                     'CircuitContext',
                                     contextOrig_0)
        }
        if (!(typeof(day_0) === 'bigint' && day_0 >= 0n && day_0 <= 4294967295n)) {
          __compactRuntime.typeError('seal',
                                     'argument 1 (argument 2 as invoked from Typescript)',
                                     'habit_poseidon.compact line 83 char 1',
                                     'Uint<0..4294967296>',
                                     day_0)
        }
        const context = __compactRuntime.copyCircuitContext(contextOrig_0);
        const partialProofData = {
          input: {
            value: _descriptor_1.toValue(day_0),
            alignment: _descriptor_1.alignment()
          },
          output: undefined,
          publicTranscript: [],
          privateTranscriptOutputs: []
        };
        const result_0 = await this._seal_0(context, partialProofData, day_0);
        partialProofData.output = { value: [], alignment: [] };
        __compactRuntime.finalizeCallProofData(context, partialProofData);
        return { result: result_0, context: context, gasCost: context.callContext.currentGasCost };
      },
      streak4: async (...args_1) => {
        if (args_1.length !== 5) {
          throw new __compactRuntime.CompactError(`streak4: expected 5 arguments (as invoked from Typescript), received ${args_1.length}`);
        }
        const contextOrig_0 = args_1[0];
        const count_0 = args_1[1];
        const min_target_0 = args_1[2];
        const not_before_0 = args_1[3];
        const nonce_0 = args_1[4];
        if (!(typeof(contextOrig_0) === 'object' && contextOrig_0.callContext.currentQueryContext != undefined)) {
          __compactRuntime.typeError('streak4',
                                     'argument 1 (as invoked from Typescript)',
                                     'habit_poseidon.compact line 140 char 1',
                                     'CircuitContext',
                                     contextOrig_0)
        }
        if (!(typeof(count_0) === 'bigint' && count_0 >= 0n && count_0 <= 255n)) {
          __compactRuntime.typeError('streak4',
                                     'argument 1 (argument 2 as invoked from Typescript)',
                                     'habit_poseidon.compact line 140 char 1',
                                     'Uint<0..256>',
                                     count_0)
        }
        if (!(typeof(min_target_0) === 'bigint' && min_target_0 >= 0n && min_target_0 <= 255n)) {
          __compactRuntime.typeError('streak4',
                                     'argument 2 (argument 3 as invoked from Typescript)',
                                     'habit_poseidon.compact line 140 char 1',
                                     'Uint<0..256>',
                                     min_target_0)
        }
        if (!(typeof(not_before_0) === 'bigint' && not_before_0 >= 0n && not_before_0 <= 4294967295n)) {
          __compactRuntime.typeError('streak4',
                                     'argument 3 (argument 4 as invoked from Typescript)',
                                     'habit_poseidon.compact line 140 char 1',
                                     'Uint<0..4294967296>',
                                     not_before_0)
        }
        if (!(nonce_0.buffer instanceof ArrayBuffer && nonce_0.BYTES_PER_ELEMENT === 1 && nonce_0.length === 32)) {
          __compactRuntime.typeError('streak4',
                                     'argument 4 (argument 5 as invoked from Typescript)',
                                     'habit_poseidon.compact line 140 char 1',
                                     'Bytes<32>',
                                     nonce_0)
        }
        const context = __compactRuntime.copyCircuitContext(contextOrig_0);
        const partialProofData = {
          input: {
            value: _descriptor_0.toValue(count_0).concat(_descriptor_0.toValue(min_target_0).concat(_descriptor_1.toValue(not_before_0).concat(_descriptor_2.toValue(nonce_0)))),
            alignment: _descriptor_0.alignment().concat(_descriptor_0.alignment().concat(_descriptor_1.alignment().concat(_descriptor_2.alignment())))
          },
          output: undefined,
          publicTranscript: [],
          privateTranscriptOutputs: []
        };
        const result_0 = await this._streak4_0(context,
                                               partialProofData,
                                               count_0,
                                               min_target_0,
                                               not_before_0,
                                               nonce_0);
        partialProofData.output = { value: _descriptor_2.toValue(result_0), alignment: _descriptor_2.alignment() };
        __compactRuntime.finalizeCallProofData(context, partialProofData);
        return { result: result_0, context: context, gasCost: context.callContext.currentGasCost };
      },
      streak8: async (...args_1) => {
        if (args_1.length !== 5) {
          throw new __compactRuntime.CompactError(`streak8: expected 5 arguments (as invoked from Typescript), received ${args_1.length}`);
        }
        const contextOrig_0 = args_1[0];
        const count_0 = args_1[1];
        const min_target_0 = args_1[2];
        const not_before_0 = args_1[3];
        const nonce_0 = args_1[4];
        if (!(typeof(contextOrig_0) === 'object' && contextOrig_0.callContext.currentQueryContext != undefined)) {
          __compactRuntime.typeError('streak8',
                                     'argument 1 (as invoked from Typescript)',
                                     'habit_poseidon.compact line 157 char 1',
                                     'CircuitContext',
                                     contextOrig_0)
        }
        if (!(typeof(count_0) === 'bigint' && count_0 >= 0n && count_0 <= 255n)) {
          __compactRuntime.typeError('streak8',
                                     'argument 1 (argument 2 as invoked from Typescript)',
                                     'habit_poseidon.compact line 157 char 1',
                                     'Uint<0..256>',
                                     count_0)
        }
        if (!(typeof(min_target_0) === 'bigint' && min_target_0 >= 0n && min_target_0 <= 255n)) {
          __compactRuntime.typeError('streak8',
                                     'argument 2 (argument 3 as invoked from Typescript)',
                                     'habit_poseidon.compact line 157 char 1',
                                     'Uint<0..256>',
                                     min_target_0)
        }
        if (!(typeof(not_before_0) === 'bigint' && not_before_0 >= 0n && not_before_0 <= 4294967295n)) {
          __compactRuntime.typeError('streak8',
                                     'argument 3 (argument 4 as invoked from Typescript)',
                                     'habit_poseidon.compact line 157 char 1',
                                     'Uint<0..4294967296>',
                                     not_before_0)
        }
        if (!(nonce_0.buffer instanceof ArrayBuffer && nonce_0.BYTES_PER_ELEMENT === 1 && nonce_0.length === 32)) {
          __compactRuntime.typeError('streak8',
                                     'argument 4 (argument 5 as invoked from Typescript)',
                                     'habit_poseidon.compact line 157 char 1',
                                     'Bytes<32>',
                                     nonce_0)
        }
        const context = __compactRuntime.copyCircuitContext(contextOrig_0);
        const partialProofData = {
          input: {
            value: _descriptor_0.toValue(count_0).concat(_descriptor_0.toValue(min_target_0).concat(_descriptor_1.toValue(not_before_0).concat(_descriptor_2.toValue(nonce_0)))),
            alignment: _descriptor_0.alignment().concat(_descriptor_0.alignment().concat(_descriptor_1.alignment().concat(_descriptor_2.alignment())))
          },
          output: undefined,
          publicTranscript: [],
          privateTranscriptOutputs: []
        };
        const result_0 = await this._streak8_0(context,
                                               partialProofData,
                                               count_0,
                                               min_target_0,
                                               not_before_0,
                                               nonce_0);
        partialProofData.output = { value: _descriptor_2.toValue(result_0), alignment: _descriptor_2.alignment() };
        __compactRuntime.finalizeCallProofData(context, partialProofData);
        return { result: result_0, context: context, gasCost: context.callContext.currentGasCost };
      }
    };
    this.impureCircuits = {
      seal: this.circuits.seal,
      streak4: this.circuits.streak4,
      streak8: this.circuits.streak8
    };
    this.provableCircuits = {
      seal: this.circuits.seal,
      streak4: this.circuits.streak4,
      streak8: this.circuits.streak8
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
    state_0.data = new __compactRuntime.ChargedState(stateValue_0);
    state_0.setOperation('seal', new __compactRuntime.ContractOperation());
    state_0.setOperation('streak4', new __compactRuntime.ContractOperation());
    state_0.setOperation('streak8', new __compactRuntime.ContractOperation());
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
                                                 value: __compactRuntime.StateValue.newCell({ value: _descriptor_0.toValue(0n),
                                                                                              alignment: _descriptor_0.alignment() }).encode() } },
                                       { push: { storage: true,
                                                 value: __compactRuntime.StateValue.newArray()
                                                          .arrayPush(__compactRuntime.StateValue.newBoundedMerkleTree(
                                                                       new __compactRuntime.StateBoundedMerkleTree(20)
                                                                     )).arrayPush(__compactRuntime.StateValue.newCell({ value: _descriptor_6.toValue(0n),
                                                                                                                        alignment: _descriptor_6.alignment() })).arrayPush(__compactRuntime.StateValue.newMap(
                                                                                                                                                                             new __compactRuntime.StateMap()
                                                                                                                                                                           ))
                                                          .encode() } },
                                       { idx: { cached: false,
                                                pushPath: true,
                                                path: [
                                                       { tag: 'value',
                                                         value: { value: _descriptor_0.toValue(2n),
                                                                  alignment: _descriptor_0.alignment() } }] } },
                                       { dup: { n: 2 } },
                                       { idx: { cached: false,
                                                pushPath: false,
                                                path: [
                                                       { tag: 'value',
                                                         value: { value: _descriptor_0.toValue(0n),
                                                                  alignment: _descriptor_0.alignment() } }] } },
                                       'root',
                                       { push: { storage: true,
                                                 value: __compactRuntime.StateValue.newNull().encode() } },
                                       { ins: { cached: true, n: 2 } },
                                       { ins: { cached: false, n: 1 } }]);
    state_0.data = new __compactRuntime.ChargedState(context.callContext.currentQueryContext.state.state);
    return {
      currentContractState: state_0,
      currentPrivateState: context.callContext.currentPrivateState,
      currentZswapLocalState: context.callContext.currentZswapLocalState
    }
  }
  _merkleTreePathRootNoLeafHash_0(path_0) {
    return { field:
               this._folder_0((...args_0) =>
                                this._merkleTreePathEntryRoot_0(...args_0),
                              this._degradeToTransient_0(path_0.leaf),
                              path_0.path) };
  }
  _merkleTreePathEntryRoot_0(recursiveDigest_0, entry_0) {
    const left_0 = entry_0.goes_left ? recursiveDigest_0 : entry_0.sibling.field;
    const right_0 = entry_0.goes_left ?
                    entry_0.sibling.field :
                    recursiveDigest_0;
    return this._transientHash_2([left_0, right_0]);
  }
  async _blockTimeLt_0(context, partialProofData, time_0) {
    return _descriptor_5.fromValue(__compactRuntime.queryLedgerState(context,
                                                                     partialProofData,
                                                                     [
                                                                      { dup: { n: 2 } },
                                                                      { idx: { cached: true,
                                                                               pushPath: false,
                                                                               path: [
                                                                                      { tag: 'value',
                                                                                        value: { value: _descriptor_0.toValue(2n),
                                                                                                 alignment: _descriptor_0.alignment() } }] } },
                                                                      { push: { storage: false,
                                                                                value: __compactRuntime.StateValue.newCell({ value: _descriptor_6.toValue(time_0),
                                                                                                                             alignment: _descriptor_6.alignment() }).encode() } },
                                                                      'lt',
                                                                      { popeq: { cached: true,
                                                                                 result: undefined } }]).value);
  }
  async _blockTimeGte_0(context, partialProofData, time_0) {
    return !await this._blockTimeLt_0(context, partialProofData, time_0);
  }
  _transientHash_0(value_0) {
    const result_0 = __compactRuntime.transientHash(_descriptor_13, value_0);
    return result_0;
  }
  _transientHash_1(value_0) {
    const result_0 = __compactRuntime.transientHash(_descriptor_14, value_0);
    return result_0;
  }
  _transientHash_2(value_0) {
    const result_0 = __compactRuntime.transientHash(_descriptor_12, value_0);
    return result_0;
  }
  _degradeToTransient_0(x_0) {
    const result_0 = __compactRuntime.degradeToTransient(x_0);
    return result_0;
  }
  _upgradeFromTransient_0(x_0) {
    const result_0 = __compactRuntime.upgradeFromTransient(x_0);
    return result_0;
  }
  _seal_opening_0(context, partialProofData) {
    const witnessContext_0 = __compactRuntime.createWitnessContext(ledger(context.callContext.currentQueryContext.state), context.callContext.currentPrivateState, context.callContext.currentQueryContext.address);
    const [nextPrivateState_0, result_0] = this.witnesses.seal_opening(witnessContext_0);
    context.callContext.currentPrivateState = nextPrivateState_0;
    if (!(typeof(result_0) === 'object' && result_0.key.buffer instanceof ArrayBuffer && result_0.key.BYTES_PER_ELEMENT === 1 && result_0.key.length === 32 && typeof(result_0.ticks) === 'bigint' && result_0.ticks >= 0n && result_0.ticks <= 255n && typeof(result_0.target) === 'bigint' && result_0.target >= 0n && result_0.target <= 255n)) {
      __compactRuntime.typeError('seal_opening',
                                 'return value',
                                 'habit_poseidon.compact line 33 char 1',
                                 'struct SealOpening<key: Bytes<32>, ticks: Uint<0..256>, target: Uint<0..256>>',
                                 result_0)
    }
    partialProofData.privateTranscriptOutputs.push({
      value: _descriptor_11.toValue(result_0),
      alignment: _descriptor_11.alignment()
    });
    return result_0;
  }
  _habit_key_0(context, partialProofData) {
    const witnessContext_0 = __compactRuntime.createWitnessContext(ledger(context.callContext.currentQueryContext.state), context.callContext.currentPrivateState, context.callContext.currentQueryContext.address);
    const [nextPrivateState_0, result_0] = this.witnesses.habit_key(witnessContext_0);
    context.callContext.currentPrivateState = nextPrivateState_0;
    if (!(result_0.buffer instanceof ArrayBuffer && result_0.BYTES_PER_ELEMENT === 1 && result_0.length === 32)) {
      __compactRuntime.typeError('habit_key',
                                 'return value',
                                 'habit_poseidon.compact line 36 char 1',
                                 'Bytes<32>',
                                 result_0)
    }
    partialProofData.privateTranscriptOutputs.push({
      value: _descriptor_2.toValue(result_0),
      alignment: _descriptor_2.alignment()
    });
    return result_0;
  }
  _first_day_0(context, partialProofData) {
    const witnessContext_0 = __compactRuntime.createWitnessContext(ledger(context.callContext.currentQueryContext.state), context.callContext.currentPrivateState, context.callContext.currentQueryContext.address);
    const [nextPrivateState_0, result_0] = this.witnesses.first_day(witnessContext_0);
    context.callContext.currentPrivateState = nextPrivateState_0;
    if (!(typeof(result_0) === 'bigint' && result_0 >= 0n && result_0 <= 4294967295n)) {
      __compactRuntime.typeError('first_day',
                                 'return value',
                                 'habit_poseidon.compact line 39 char 1',
                                 'Uint<0..4294967296>',
                                 result_0)
    }
    partialProofData.privateTranscriptOutputs.push({
      value: _descriptor_1.toValue(result_0),
      alignment: _descriptor_1.alignment()
    });
    return result_0;
  }
  _week_opening_0(context, partialProofData, i_0) {
    const witnessContext_0 = __compactRuntime.createWitnessContext(ledger(context.callContext.currentQueryContext.state), context.callContext.currentPrivateState, context.callContext.currentQueryContext.address);
    const [nextPrivateState_0, result_0] = this.witnesses.week_opening(witnessContext_0,
                                                                       i_0);
    context.callContext.currentPrivateState = nextPrivateState_0;
    if (!(typeof(result_0) === 'object' && typeof(result_0.ticks) === 'bigint' && result_0.ticks >= 0n && result_0.ticks <= 255n && typeof(result_0.target) === 'bigint' && result_0.target >= 0n && result_0.target <= 255n)) {
      __compactRuntime.typeError('week_opening',
                                 'return value',
                                 'habit_poseidon.compact line 42 char 1',
                                 'struct WeekOpening<ticks: Uint<0..256>, target: Uint<0..256>>',
                                 result_0)
    }
    partialProofData.privateTranscriptOutputs.push({
      value: _descriptor_7.toValue(result_0),
      alignment: _descriptor_7.alignment()
    });
    return result_0;
  }
  _week_path_0(context, partialProofData, leaf_0) {
    const witnessContext_0 = __compactRuntime.createWitnessContext(ledger(context.callContext.currentQueryContext.state), context.callContext.currentPrivateState, context.callContext.currentQueryContext.address);
    const [nextPrivateState_0, result_0] = this.witnesses.week_path(witnessContext_0,
                                                                    leaf_0);
    context.callContext.currentPrivateState = nextPrivateState_0;
    if (!(typeof(result_0) === 'object' && result_0.leaf.buffer instanceof ArrayBuffer && result_0.leaf.BYTES_PER_ELEMENT === 1 && result_0.leaf.length === 32 && Array.isArray(result_0.path) && result_0.path.length === 20 && result_0.path.every((t) => typeof(t) === 'object' && typeof(t.sibling) === 'object' && typeof(t.sibling.field) === 'bigint' && t.sibling.field >= 0 && t.sibling.field <= __compactRuntime.MAX_FIELD && typeof(t.goes_left) === 'boolean'))) {
      __compactRuntime.typeError('week_path',
                                 'return value',
                                 'habit_poseidon.compact line 45 char 1',
                                 'struct MerkleTreePath<leaf: Bytes<32>, path: Vector<20, struct MerkleTreePathEntry<sibling: struct MerkleTreeDigest<field: Field>, goes_left: Boolean>>>',
                                 result_0)
    }
    partialProofData.privateTranscriptOutputs.push({
      value: _descriptor_10.toValue(result_0),
      alignment: _descriptor_10.alignment()
    });
    return result_0;
  }
  _streak_root_0(context, partialProofData) {
    const witnessContext_0 = __compactRuntime.createWitnessContext(ledger(context.callContext.currentQueryContext.state), context.callContext.currentPrivateState, context.callContext.currentQueryContext.address);
    const [nextPrivateState_0, result_0] = this.witnesses.streak_root(witnessContext_0);
    context.callContext.currentPrivateState = nextPrivateState_0;
    if (!(typeof(result_0) === 'object' && typeof(result_0.field) === 'bigint' && result_0.field >= 0 && result_0.field <= __compactRuntime.MAX_FIELD)) {
      __compactRuntime.typeError('streak_root',
                                 'return value',
                                 'habit_poseidon.compact line 48 char 1',
                                 'struct MerkleTreeDigest<field: Field>',
                                 result_0)
    }
    partialProofData.privateTranscriptOutputs.push({
      value: _descriptor_4.toValue(result_0),
      alignment: _descriptor_4.alignment()
    });
    return result_0;
  }
  _DAY_SECS_0() { return 86400n; }
  _GRACE_SECS_0() { return 172800n; }
  _leaf_v2_0(key_0, day_0, ticks_0, target_0) {
    return this._upgradeFromTransient_0(this._transientHash_0([new Uint8Array([109, 101, 116, 105, 115, 58, 104, 97, 98, 105, 116, 58, 108, 101, 97, 102, 58, 118, 50, 112, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]),
                                                               key_0,
                                                               day_0,
                                                               ticks_0,
                                                               target_0]));
  }
  _habit_tag_0(key_0, nonce_0) {
    return this._upgradeFromTransient_0(this._transientHash_1([new Uint8Array([109, 101, 116, 105, 115, 58, 104, 97, 98, 105, 116, 58, 116, 97, 103, 58, 118, 50, 112, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]),
                                                               key_0,
                                                               nonce_0]));
  }
  async _seal_0(context, partialProofData, day_0) {
    const d_0 = day_0;
    const start_0 = ((t1) => {
                      if (t1 > 18446744073709551615n) {
                        throw new __compactRuntime.CompactError('habit_poseidon.compact line 85 char 17: cast from Field or Uint value to smaller Uint value failed: ' + t1 + ' is greater than 18446744073709551615');
                      }
                      return t1;
                    })(d_0 * this._DAY_SECS_0());
    __compactRuntime.assert(await this._blockTimeGte_0(context,
                                                       partialProofData,
                                                       start_0),
                            'week has not started');
    __compactRuntime.assert(await this._blockTimeLt_0(context,
                                                      partialProofData,
                                                      ((t1) => {
                                                        if (t1 > 18446744073709551615n) {
                                                          throw new __compactRuntime.CompactError('habit_poseidon.compact line 87 char 22: cast from Field or Uint value to smaller Uint value failed: ' + t1 + ' is greater than 18446744073709551615');
                                                        }
                                                        return t1;
                                                      })(start_0
                                                         +
                                                         7n * this._DAY_SECS_0()
                                                         +
                                                         this._GRACE_SECS_0())),
                            'sealed too late');
    const o_0 = this._seal_opening_0(context, partialProofData);
    const leaf_0 = this._leaf_v2_0(o_0.key, d_0, o_0.ticks, o_0.target);
    __compactRuntime.assert(!_descriptor_5.fromValue(__compactRuntime.queryLedgerState(context,
                                                                                       partialProofData,
                                                                                       [
                                                                                        { dup: { n: 0 } },
                                                                                        { idx: { cached: false,
                                                                                                 pushPath: false,
                                                                                                 path: [
                                                                                                        { tag: 'value',
                                                                                                          value: { value: _descriptor_0.toValue(0n),
                                                                                                                   alignment: _descriptor_0.alignment() } }] } },
                                                                                        { idx: { cached: false,
                                                                                                 pushPath: false,
                                                                                                 path: [
                                                                                                        { tag: 'value',
                                                                                                          value: { value: _descriptor_0.toValue(1n),
                                                                                                                   alignment: _descriptor_0.alignment() } }] } },
                                                                                        { push: { storage: false,
                                                                                                  value: __compactRuntime.StateValue.newCell({ value: _descriptor_6.toValue(1048576n),
                                                                                                                                               alignment: _descriptor_6.alignment() }).encode() } },
                                                                                        'lt',
                                                                                        'neg',
                                                                                        { popeq: { cached: true,
                                                                                                   result: undefined } }]).value),
                            'seal tree full');
    __compactRuntime.queryLedgerState(context,
                                      partialProofData,
                                      [
                                       { idx: { cached: false,
                                                pushPath: true,
                                                path: [
                                                       { tag: 'value',
                                                         value: { value: _descriptor_0.toValue(0n),
                                                                  alignment: _descriptor_0.alignment() } }] } },
                                       { idx: { cached: false,
                                                pushPath: true,
                                                path: [
                                                       { tag: 'value',
                                                         value: { value: _descriptor_0.toValue(0n),
                                                                  alignment: _descriptor_0.alignment() } }] } },
                                       { dup: { n: 2 } },
                                       { idx: { cached: false,
                                                pushPath: false,
                                                path: [
                                                       { tag: 'value',
                                                         value: { value: _descriptor_0.toValue(1n),
                                                                  alignment: _descriptor_0.alignment() } }] } },
                                       { push: { storage: true,
                                                 value: __compactRuntime.StateValue.newCell({ value: _descriptor_2.toValue(leaf_0),
                                                                                              alignment: _descriptor_2.alignment() }).encode() } },
                                       { ins: { cached: false, n: 1 } },
                                       { ins: { cached: true, n: 1 } },
                                       { idx: { cached: false,
                                                pushPath: true,
                                                path: [
                                                       { tag: 'value',
                                                         value: { value: _descriptor_0.toValue(1n),
                                                                  alignment: _descriptor_0.alignment() } }] } },
                                       { addi: { immediate: 1 } },
                                       { ins: { cached: true, n: 1 } },
                                       { idx: { cached: false,
                                                pushPath: true,
                                                path: [
                                                       { tag: 'value',
                                                         value: { value: _descriptor_0.toValue(2n),
                                                                  alignment: _descriptor_0.alignment() } }] } },
                                       { dup: { n: 2 } },
                                       { idx: { cached: false,
                                                pushPath: false,
                                                path: [
                                                       { tag: 'value',
                                                         value: { value: _descriptor_0.toValue(0n),
                                                                  alignment: _descriptor_0.alignment() } }] } },
                                       'root',
                                       { push: { storage: true,
                                                 value: __compactRuntime.StateValue.newNull().encode() } },
                                       { ins: { cached: false, n: 1 } },
                                       { ins: { cached: true, n: 2 } }]);
    return [];
  }
  async _check_week_0(context,
                      partialProofData,
                      key_0,
                      d0_0,
                      i_0,
                      count_0,
                      min_target_0,
                      r_0)
  {
    if (i_0 < count_0) {
      const w_0 = this._week_opening_0(context, partialProofData, i_0);
      let t_0;
      __compactRuntime.assert((t_0 = w_0.ticks, t_0 <= 7n), 'more than 7 ticks');
      let t_1;
      __compactRuntime.assert((t_1 = w_0.target, t_1 >= min_target_0),
                              'target below the claimed minimum');
      let t_2;
      __compactRuntime.assert((t_2 = w_0.ticks, t_2 >= w_0.target),
                              'week not met');
      const day_0 = ((t1) => {
                      if (t1 > 4294967295n) {
                        throw new __compactRuntime.CompactError('habit_poseidon.compact line 110 char 17: cast from Field or Uint value to smaller Uint value failed: ' + t1 + ' is greater than 4294967295');
                      }
                      return t1;
                    })(d0_0 + 7n * i_0);
      const leaf_0 = this._leaf_v2_0(key_0, day_0, w_0.ticks, w_0.target);
      const p_0 = this._week_path_0(context, partialProofData, leaf_0);
      const root_0 = this._merkleTreePathRootNoLeafHash_0({ leaf: leaf_0,
                                                            path: p_0.path });
      __compactRuntime.assert(this._equal_0(root_0, r_0), 'week not sealed');
    }
    return [];
  }
  async _streak_head_0(context,
                       partialProofData,
                       count_0,
                       max_0,
                       min_target_0,
                       not_before_0,
                       d0_0,
                       r_0)
  {
    __compactRuntime.assert(count_0 >= 1n && count_0 <= max_0, 'bad count');
    __compactRuntime.assert(min_target_0 >= 1n && min_target_0 <= 7n,
                            'bad min target');
    __compactRuntime.assert(_descriptor_5.fromValue(__compactRuntime.queryLedgerState(context,
                                                                                      partialProofData,
                                                                                      [
                                                                                       { dup: { n: 0 } },
                                                                                       { idx: { cached: false,
                                                                                                pushPath: false,
                                                                                                path: [
                                                                                                       { tag: 'value',
                                                                                                         value: { value: _descriptor_0.toValue(0n),
                                                                                                                  alignment: _descriptor_0.alignment() } }] } },
                                                                                       { idx: { cached: false,
                                                                                                pushPath: false,
                                                                                                path: [
                                                                                                       { tag: 'value',
                                                                                                         value: { value: _descriptor_0.toValue(2n),
                                                                                                                  alignment: _descriptor_0.alignment() } }] } },
                                                                                       { push: { storage: false,
                                                                                                 value: __compactRuntime.StateValue.newCell({ value: _descriptor_4.toValue(r_0),
                                                                                                                                              alignment: _descriptor_4.alignment() }).encode() } },
                                                                                       'member',
                                                                                       { popeq: { cached: true,
                                                                                                  result: undefined } }]).value),
                            'unknown seals root');
    let t_0;
    __compactRuntime.assert((t_0 = ((t1) => {
                                     if (t1 > 4294967295n) {
                                       throw new __compactRuntime.CompactError('habit_poseidon.compact line 132 char 10: cast from Field or Uint value to smaller Uint value failed: ' + t1 + ' is greater than 4294967295');
                                     }
                                     return t1;
                                   })(d0_0
                                      +
                                      7n
                                      *
                                      (__compactRuntime.assert(count_0 >= 1n,
                                                               'result of subtraction would be negative'),
                                       count_0 - 1n)),
                             t_0 >= not_before_0),
                            'streak ended too early');
    return [];
  }
  async _streak4_0(context,
                   partialProofData,
                   count_0,
                   min_target_0,
                   not_before_0,
                   nonce_0)
  {
    const c_0 = count_0;
    const mt_0 = min_target_0;
    const key_0 = this._habit_key_0(context, partialProofData);
    const d0_0 = this._first_day_0(context, partialProofData);
    const r_0 = this._streak_root_0(context, partialProofData);
    await this._streak_head_0(context,
                              partialProofData,
                              c_0,
                              4n,
                              mt_0,
                              not_before_0,
                              d0_0,
                              r_0);
    await this._folder_1(context,
                         partialProofData,
                         (async (context, partialProofData, t_0, i_0) =>
                          {
                            await this._check_week_0(context,
                                                     partialProofData,
                                                     key_0,
                                                     d0_0,
                                                     i_0,
                                                     c_0,
                                                     mt_0,
                                                     r_0);
                            return t_0;
                          }),
                         [],
                         [0n, 1n, 2n, 3n]);
    return this._habit_tag_0(key_0, nonce_0);
  }
  async _streak8_0(context,
                   partialProofData,
                   count_0,
                   min_target_0,
                   not_before_0,
                   nonce_0)
  {
    const c_0 = count_0;
    const mt_0 = min_target_0;
    const key_0 = this._habit_key_0(context, partialProofData);
    const d0_0 = this._first_day_0(context, partialProofData);
    const r_0 = this._streak_root_0(context, partialProofData);
    await this._streak_head_0(context,
                              partialProofData,
                              c_0,
                              8n,
                              mt_0,
                              not_before_0,
                              d0_0,
                              r_0);
    await this._folder_2(context,
                         partialProofData,
                         (async (context, partialProofData, t_0, i_0) =>
                          {
                            await this._check_week_0(context,
                                                     partialProofData,
                                                     key_0,
                                                     d0_0,
                                                     i_0,
                                                     c_0,
                                                     mt_0,
                                                     r_0);
                            return t_0;
                          }),
                         [],
                         [0n, 1n, 2n, 3n, 4n, 5n, 6n, 7n]);
    return this._habit_tag_0(key_0, nonce_0);
  }
  _folder_0(f, x, a0) {
    for (let i = 0; i < 20; i++) { x = f(x, a0[i]); }
    return x;
  }
  _equal_0(x0, y0) {
    {
      let x1 = x0.field;
      let y1 = y0.field;
      if (x1 !== y1) { return false; }
    }
    return true;
  }
  async _folder_1(context, partialProofData, f, x, a0) {
    for (let i = 0; i < 4; i++) { x = await f(context, partialProofData, x, a0[i]); }
    return x;
  }
  async _folder_2(context, partialProofData, f, x, a0) {
    for (let i = 0; i < 8; i++) { x = await f(context, partialProofData, x, a0[i]); }
    return x;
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
    seals: {
      isFull(...args_0) {
        if (args_0.length !== 0) {
          throw new __compactRuntime.CompactError(`isFull: expected 0 arguments, received ${args_0.length}`);
        }
        return _descriptor_5.fromValue(__compactRuntime.queryLedgerState(context,
                                                                         partialProofData,
                                                                         [
                                                                          { dup: { n: 0 } },
                                                                          { idx: { cached: false,
                                                                                   pushPath: false,
                                                                                   path: [
                                                                                          { tag: 'value',
                                                                                            value: { value: _descriptor_0.toValue(0n),
                                                                                                     alignment: _descriptor_0.alignment() } }] } },
                                                                          { idx: { cached: false,
                                                                                   pushPath: false,
                                                                                   path: [
                                                                                          { tag: 'value',
                                                                                            value: { value: _descriptor_0.toValue(1n),
                                                                                                     alignment: _descriptor_0.alignment() } }] } },
                                                                          { push: { storage: false,
                                                                                    value: __compactRuntime.StateValue.newCell({ value: _descriptor_6.toValue(1048576n),
                                                                                                                                 alignment: _descriptor_6.alignment() }).encode() } },
                                                                          'lt',
                                                                          'neg',
                                                                          { popeq: { cached: true,
                                                                                     result: undefined } }]).value);
      },
      checkRoot(...args_0) {
        if (args_0.length !== 1) {
          throw new __compactRuntime.CompactError(`checkRoot: expected 1 argument, received ${args_0.length}`);
        }
        const rt_0 = args_0[0];
        if (!(typeof(rt_0) === 'object' && typeof(rt_0.field) === 'bigint' && rt_0.field >= 0 && rt_0.field <= __compactRuntime.MAX_FIELD)) {
          __compactRuntime.typeError('checkRoot',
                                     'argument 1',
                                     'habit_poseidon.compact line 30 char 1',
                                     'struct MerkleTreeDigest<field: Field>',
                                     rt_0)
        }
        return _descriptor_5.fromValue(__compactRuntime.queryLedgerState(context,
                                                                         partialProofData,
                                                                         [
                                                                          { dup: { n: 0 } },
                                                                          { idx: { cached: false,
                                                                                   pushPath: false,
                                                                                   path: [
                                                                                          { tag: 'value',
                                                                                            value: { value: _descriptor_0.toValue(0n),
                                                                                                     alignment: _descriptor_0.alignment() } }] } },
                                                                          { idx: { cached: false,
                                                                                   pushPath: false,
                                                                                   path: [
                                                                                          { tag: 'value',
                                                                                            value: { value: _descriptor_0.toValue(2n),
                                                                                                     alignment: _descriptor_0.alignment() } }] } },
                                                                          { push: { storage: false,
                                                                                    value: __compactRuntime.StateValue.newCell({ value: _descriptor_4.toValue(rt_0),
                                                                                                                                 alignment: _descriptor_4.alignment() }).encode() } },
                                                                          'member',
                                                                          { popeq: { cached: true,
                                                                                     result: undefined } }]).value);
      },
      root(...args_0) {
        if (args_0.length !== 0) {
          throw new __compactRuntime.CompactError(`root: expected 0 arguments, received ${args_0.length}`);
        }
        const self_0 = state.asArray()[0];
        return ((result) => result             ? __compactRuntime.CompactTypeMerkleTreeDigest.fromValue(result)             : undefined)(self_0.asArray()[0].asBoundedMerkleTree().rehash().root()?.value);
      },
      firstFree(...args_0) {
        if (args_0.length !== 0) {
          throw new __compactRuntime.CompactError(`first_free: expected 0 arguments, received ${args_0.length}`);
        }
        const self_0 = state.asArray()[0];
        return __compactRuntime.CompactTypeField.fromValue(self_0.asArray()[1].asCell().value);
      },
      pathForLeaf(...args_0) {
        if (args_0.length !== 2) {
          throw new __compactRuntime.CompactError(`path_for_leaf: expected 2 arguments, received ${args_0.length}`);
        }
        const index_0 = args_0[0];
        const leaf_0 = args_0[1];
        if (!(typeof(index_0) === 'bigint' && index_0 >= 0 && index_0 <= __compactRuntime.MAX_FIELD)) {
          __compactRuntime.typeError('path_for_leaf',
                                     'argument 1',
                                     'habit_poseidon.compact line 30 char 1',
                                     'Field',
                                     index_0)
        }
        if (!(leaf_0.buffer instanceof ArrayBuffer && leaf_0.BYTES_PER_ELEMENT === 1 && leaf_0.length === 32)) {
          __compactRuntime.typeError('path_for_leaf',
                                     'argument 2',
                                     'habit_poseidon.compact line 30 char 1',
                                     'Bytes<32>',
                                     leaf_0)
        }
        const self_0 = state.asArray()[0];
        return ((result) => result             ? new __compactRuntime.CompactTypeMerkleTreePath(20, _descriptor_2).fromValue(result)             : undefined)(  self_0.asArray()[0].asBoundedMerkleTree().rehash().pathForLeaf(    index_0,    {      value: _descriptor_2.toValue(leaf_0),      alignment: _descriptor_2.alignment()    }  )?.value);
      },
      findPathForLeaf(...args_0) {
        if (args_0.length !== 1) {
          throw new __compactRuntime.CompactError(`find_path_for_leaf: expected 1 argument, received ${args_0.length}`);
        }
        const leaf_0 = args_0[0];
        if (!(leaf_0.buffer instanceof ArrayBuffer && leaf_0.BYTES_PER_ELEMENT === 1 && leaf_0.length === 32)) {
          __compactRuntime.typeError('find_path_for_leaf',
                                     'argument 1',
                                     'habit_poseidon.compact line 30 char 1',
                                     'Bytes<32>',
                                     leaf_0)
        }
        const self_0 = state.asArray()[0];
        return ((result) => result             ? new __compactRuntime.CompactTypeMerkleTreePath(20, _descriptor_2).fromValue(result)             : undefined)(  self_0.asArray()[0].asBoundedMerkleTree().rehash().findPathForLeaf(    {      value: _descriptor_2.toValue(leaf_0),      alignment: _descriptor_2.alignment()    }  )?.value);
      },
      history(...args_0) {
        if (args_0.length !== 0) {
          throw new __compactRuntime.CompactError(`history: expected 0 arguments, received ${args_0.length}`);
        }
        const self_0 = state.asArray()[0];
        return self_0.asArray()[2].asMap().keys().map(  (elem) => __compactRuntime.CompactTypeMerkleTreeDigest.fromValue(elem.value))[Symbol.iterator]();
      }
    }
  };
}
const _emptyContext = {
  callContext: { currentQueryContext: new __compactRuntime.QueryContext(new __compactRuntime.ContractState().data, __compactRuntime.dummyContractAddress()), currentGasCost: __compactRuntime.emptyRunningCost() }
};
const _dummyContract = new Contract({
  seal_opening: (...args) => undefined,
  habit_key: (...args) => undefined,
  first_day: (...args) => undefined,
  week_opening: (...args) => undefined,
  week_path: (...args) => undefined,
  streak_root: (...args) => undefined
});
export const pureCircuits = {
  leaf_v2: (...args_0) => {
    if (args_0.length !== 4) {
      throw new __compactRuntime.CompactError(`leaf_v2: expected 4 arguments (as invoked from Typescript), received ${args_0.length}`);
    }
    const key_0 = args_0[0];
    const day_0 = args_0[1];
    const ticks_0 = args_0[2];
    const target_0 = args_0[3];
    if (!(key_0.buffer instanceof ArrayBuffer && key_0.BYTES_PER_ELEMENT === 1 && key_0.length === 32)) {
      __compactRuntime.typeError('leaf_v2',
                                 'argument 1',
                                 'habit_poseidon.compact line 61 char 1',
                                 'Bytes<32>',
                                 key_0)
    }
    if (!(typeof(day_0) === 'bigint' && day_0 >= 0n && day_0 <= 4294967295n)) {
      __compactRuntime.typeError('leaf_v2',
                                 'argument 2',
                                 'habit_poseidon.compact line 61 char 1',
                                 'Uint<0..4294967296>',
                                 day_0)
    }
    if (!(typeof(ticks_0) === 'bigint' && ticks_0 >= 0n && ticks_0 <= 255n)) {
      __compactRuntime.typeError('leaf_v2',
                                 'argument 3',
                                 'habit_poseidon.compact line 61 char 1',
                                 'Uint<0..256>',
                                 ticks_0)
    }
    if (!(typeof(target_0) === 'bigint' && target_0 >= 0n && target_0 <= 255n)) {
      __compactRuntime.typeError('leaf_v2',
                                 'argument 4',
                                 'habit_poseidon.compact line 61 char 1',
                                 'Uint<0..256>',
                                 target_0)
    }
    return _dummyContract._leaf_v2_0(key_0, day_0, ticks_0, target_0);
  },
  habit_tag: (...args_0) => {
    if (args_0.length !== 2) {
      throw new __compactRuntime.CompactError(`habit_tag: expected 2 arguments (as invoked from Typescript), received ${args_0.length}`);
    }
    const key_0 = args_0[0];
    const nonce_0 = args_0[1];
    if (!(key_0.buffer instanceof ArrayBuffer && key_0.BYTES_PER_ELEMENT === 1 && key_0.length === 32)) {
      __compactRuntime.typeError('habit_tag',
                                 'argument 1',
                                 'habit_poseidon.compact line 73 char 1',
                                 'Bytes<32>',
                                 key_0)
    }
    if (!(nonce_0.buffer instanceof ArrayBuffer && nonce_0.BYTES_PER_ELEMENT === 1 && nonce_0.length === 32)) {
      __compactRuntime.typeError('habit_tag',
                                 'argument 2',
                                 'habit_poseidon.compact line 73 char 1',
                                 'Bytes<32>',
                                 nonce_0)
    }
    return _dummyContract._habit_tag_0(key_0, nonce_0);
  }
};
export const expectedVk = {
  'seal': '59d990970aa3b103354f84e9d08ef72becd5d4cba18195628d7606cdb6f40faf',
  'streak4': '0bdc5474056153bbbf996cc8341674e4052fce052fe7063c5a23c4b1ee563f9b',
  'streak8': 'd645acb291c7bfd215d5f9885fe6be8f68b0546b4776d196b4368f7454bcbde6',
};

export const circuitSignatures = {
  'leaf_v2': {pure: true, provable: false, argumentTypes: [{tag: 'Bytes', length: 32}, {tag: 'Uint', maxval: '4294967295'}, {tag: 'Uint', maxval: '255'}, {tag: 'Uint', maxval: '255'}], resultType: {tag: 'Bytes', length: 32}},
  'habit_tag': {pure: true, provable: false, argumentTypes: [{tag: 'Bytes', length: 32}, {tag: 'Bytes', length: 32}], resultType: {tag: 'Bytes', length: 32}},
  'seal': {pure: false, provable: true, argumentTypes: [{tag: 'Uint', maxval: '4294967295'}], resultType: {tag: 'Tuple', types: []}},
  'streak4': {pure: false, provable: true, argumentTypes: [{tag: 'Uint', maxval: '255'}, {tag: 'Uint', maxval: '255'}, {tag: 'Uint', maxval: '4294967295'}, {tag: 'Bytes', length: 32}], resultType: {tag: 'Bytes', length: 32}},
  'streak8': {pure: false, provable: true, argumentTypes: [{tag: 'Uint', maxval: '255'}, {tag: 'Uint', maxval: '255'}, {tag: 'Uint', maxval: '4294967295'}, {tag: 'Bytes', length: 32}], resultType: {tag: 'Bytes', length: 32}},
};

export const declaredInterfaces = {};

//# sourceMappingURL=index.js.map
