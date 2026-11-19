// A test wallet for the notarize page: midnight-js testkit's
// DAppConnectorWalletAdapter (a seed-backed wallet that proves in-process),
// running in Node, offered to the page as `window.midnight[<id>]` through a
// Playwright binding.
//
// Page side (an init script, so it exists before the page's own scripts):
//   window.midnight[id] = { name, rdns, icon, apiVersion, connect(networkId) }
//   connect() and every ConnectedAPI method forward to the binding
//   `__metisTestWallet({walletId, method, args})`.
//
// Node side: the binding calls the real adapter. Two things can't cross the
// binding as they are:
//   - Uint8Array / bigint: sent as {$bytes: base64} / {$bigint: "…"}.
//   - getProvingProvider(keyMaterialProvider): the key material provider is a
//     page object (it fetches keys from Metis). The page keeps it under a
//     number; the Node-side stand-in reads keys back through page.evaluate.
//     The ProvingProvider the adapter returns stays in Node under a handle;
//     the page gets an object whose check/prove forward to it.
//
// Errors cross as plain objects and are rebuilt in the page with their
// DApp Connector fields (type, code, reason), so the page sees what a real
// wallet would throw.
//
// `behaviour` lets a test act like a user or a misconfigured wallet:
//   { reject: 'connect' | 'balance' }   the user declines at that step
//   { expectNetwork: 'preview' }        the wallet is on another network (connect throws)
//   { reportNetwork: 'preview' }        connect succeeds, getConfiguration reports another network

import { DAppConnectorInitialAPI, DAppConnectorWalletAdapter } from '@midnight-ntwrk/testkit-js';

const rejected = (reason) =>
  Object.assign(new Error(reason), { type: 'DAppConnectorAPIError', code: 'Rejected', reason });

function encode(v) {
  if (v instanceof Uint8Array) return { $bytes: Buffer.from(v).toString('base64') };
  if (typeof v === 'bigint') return { $bigint: v.toString() };
  if (v === undefined) return { $undefined: true };
  if (Array.isArray(v)) return v.map(encode);
  if (v !== null && typeof v === 'object') return Object.fromEntries(Object.entries(v).map(([k, x]) => [k, encode(x)]));
  return v;
}

function decode(v) {
  if (Array.isArray(v)) return v.map(decode);
  if (v !== null && typeof v === 'object') {
    if ('$bytes' in v) return new Uint8Array(Buffer.from(v.$bytes, 'base64'));
    if ('$bigint' in v) return BigInt(v.$bigint);
    if ('$undefined' in v) return undefined;
    return Object.fromEntries(Object.entries(v).map(([k, x]) => [k, decode(x)]));
  }
  return v;
}

const errorObject = (e) => ({
  message: e instanceof Error ? e.message : String(e),
  name: e instanceof Error ? e.name : 'Error',
  type: e?.type,
  code: e?.code,
  reason: e?.reason,
});

/** The page-side script: installs the wallets described by `wallets` ([{id, name, rdns, apiVersion}]). */
function pageScript(wallets) {
  const enc = `
    const enc = (v) => {
      if (v instanceof Uint8Array) { let s = ''; for (const b of v) s += String.fromCharCode(b); return { $bytes: btoa(s) }; }
      if (typeof v === 'bigint') return { $bigint: v.toString() };
      if (v === undefined) return { $undefined: true };
      if (Array.isArray(v)) return v.map(enc);
      if (v !== null && typeof v === 'object') return Object.fromEntries(Object.entries(v).map(([k, x]) => [k, enc(x)]));
      return v;
    };
    const dec = (v) => {
      if (Array.isArray(v)) return v.map(dec);
      if (v !== null && typeof v === 'object') {
        if ('$bytes' in v) return Uint8Array.from(atob(v.$bytes), (c) => c.charCodeAt(0));
        if ('$bigint' in v) return BigInt(v.$bigint);
        if ('$undefined' in v) return undefined;
        return Object.fromEntries(Object.entries(v).map(([k, x]) => [k, dec(x)]));
      }
      return v;
    };`;
  return `(() => {
    ${enc}
    const call = async (walletId, method, args) => {
      const r = await window.__metisTestWallet({ walletId, method, args: enc(args) });
      if (r.error) {
        const e = new Error(r.error.message);
        e.name = r.error.name;
        if (r.error.type) Object.assign(e, { type: r.error.type, code: r.error.code, reason: r.error.reason });
        throw e;
      }
      return dec(r.value);
    };
    window.__metisKmps = [];
    const methods = ['getShieldedBalances', 'getUnshieldedBalances', 'getDustBalance', 'getShieldedAddresses',
      'getUnshieldedAddress', 'getDustAddress', 'getTxHistory', 'balanceUnsealedTransaction', 'balanceSealedTransaction',
      'makeTransfer', 'makeIntent', 'signData', 'submitTransaction', 'getConfiguration', 'getConnectionStatus', 'hintUsage'];
    const connected = (id) => {
      const api = {};
      for (const m of methods) api[m] = (...args) => call(id, m, args);
      api.getProvingProvider = async (kmp) => {
        const kmpId = window.__metisKmps.push(kmp) - 1;
        const handle = await call(id, 'getProvingProvider', [kmpId]);
        return {
          check: (preimage, keyLocation) => call(id, 'pp.check', [handle, preimage, keyLocation]),
          prove: (preimage, keyLocation, overwrite) => call(id, 'pp.prove', [handle, preimage, keyLocation, overwrite]),
        };
      };
      return api;
    };
    window.midnight = window.midnight || {};
    for (const w of ${JSON.stringify(wallets)}) {
      window.midnight[w.id] = Object.freeze({
        name: w.name, rdns: w.rdns, icon: 'data:image/svg+xml;base64,PHN2ZyB4bWxucz0iaHR0cDovL3d3dy53My5vcmcvMjAwMC9zdmciLz4=',
        apiVersion: w.apiVersion,
        connect: async (networkId) => { await call(w.id, 'connect', [networkId]); return connected(w.id); },
      });
    }
  })();`;
}

/**
 * Offer test wallets to every page of `context`.
 * @param {import('playwright-core').BrowserContext} context
 * @param {Array<{id: string, name: string, walletProvider: object, env: object, behaviour?: object}>} wallets
 * @returns {{calls: Array<{walletId: string, method: string}>}} what the page asked for
 */
export async function offerTestWallets(context, wallets) {
  const calls = [];
  const state = new Map();
  for (const w of wallets) {
    const behaviour = w.behaviour ?? {};
    const env = behaviour.reportNetwork ? { ...w.env, networkId: behaviour.reportNetwork } : w.env;
    const adapter = new DAppConnectorWalletAdapter(w.walletProvider, env);
    const initial = new DAppConnectorInitialAPI(adapter, behaviour.expectNetwork ?? w.env.networkId, {
      name: w.name,
      rdns: 'test.metis.wallet',
      apiVersion: '4.1.0',
    });
    state.set(w.id, { adapter, initial, behaviour, connected: false, provers: [] });
  }

  await context.exposeBinding('__metisTestWallet', async ({ page }, { walletId, method, args }) => {
    calls.push({ walletId, method });
    const w = state.get(walletId);
    try {
      if (!w) throw new Error(`no test wallet ${walletId}`);
      const a = decode(args);
      if (method === 'connect') {
        if (w.behaviour.reject === 'connect') throw rejected('The user declined the connection');
        await w.initial.connect(a[0]);
        w.connected = true;
        return { value: true };
      }
      if (!w.connected) throw Object.assign(new Error('not connected'), { type: 'DAppConnectorAPIError', code: 'Disconnected', reason: 'not connected' });
      if (method === 'getProvingProvider') {
        const kmpId = a[0];
        const read = (kind) => async (keyLocation) =>
          new Uint8Array(
            Buffer.from(
              await page.evaluate(
                async ({ kmpId, kind, keyLocation }) => {
                  const bytes = await window.__metisKmps[kmpId][kind](keyLocation);
                  let s = '';
                  for (const b of bytes) s += String.fromCharCode(b);
                  return btoa(s);
                },
                { kmpId, kind, keyLocation },
              ),
              'base64',
            ),
          );
        const pp = await w.adapter.getProvingProvider({
          getZKIR: read('getZKIR'),
          getProverKey: read('getProverKey'),
          getVerifierKey: read('getVerifierKey'),
        });
        return { value: w.provers.push(pp) - 1 };
      }
      if (method === 'pp.check' || method === 'pp.prove') {
        const [handle, ...rest] = a;
        const pp = w.provers[handle];
        if (!pp) throw new Error(`no proving provider ${handle}`);
        return { value: encode(method === 'pp.check' ? await pp.check(...rest) : await pp.prove(...rest)) };
      }
      if (method === 'balanceUnsealedTransaction' && w.behaviour.reject === 'balance') {
        throw rejected('The user declined to sign and pay for the transaction');
      }
      if (typeof w.adapter[method] !== 'function') throw new Error(`unknown wallet method ${method}`);
      return { value: encode(await w.adapter[method](...a)) };
    } catch (e) {
      return { error: errorObject(e) };
    }
  });
  await context.addInitScript({
    content: pageScript(wallets.map((w) => ({ id: w.id, name: w.name, rdns: 'test.metis.wallet', apiVersion: '4.1.0' }))),
  });
  return { calls };
}
