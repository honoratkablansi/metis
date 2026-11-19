// The notarize page: Metis opens it in the system browser on
// http://127.0.0.1:<port>/notarize?token=…, the user picks a wallet, the
// wallet proves, pays and submits, and the page reports back to Metis.

import type { ConnectedAPI } from '@midnightntwrk/dapp-connector-api';
import { classify, trackWalletErrors } from './errors.js';
import { type FailureCode, Metis, PageError, type Session } from './metis.js';
import { notarize, type Phase } from './notarize.js';
import { type FoundWallet, discoverWallets, safeIcon } from './wallets.js';

const $ = <T extends HTMLElement>(id: string): T => {
  const el = document.getElementById(id);
  if (el === null) throw new Error(`missing #${id}`);
  return el as T;
};

/** Set the status line. `state` drives the styling and is what tests wait on. */
function show(state: 'loading' | 'choose' | 'working' | 'done' | 'error' | 'no-wallet', text: string, code?: string): void {
  const status = $('status');
  status.dataset.state = state;
  if (code === undefined) delete status.dataset.code;
  else status.dataset.code = code;
  status.textContent = text;
  document.body.dataset.state = state;
}

function short(hex: string): string {
  return hex.length > 20 ? `${hex.slice(0, 10)}…${hex.slice(-8)}` : hex;
}

let finished = false;
let busy = false;

function renderSession(s: Session): void {
  $('title').textContent = s.title || '(untitled)';
  $('kind').textContent = s.kind === 'project' ? 'Project' : 'Task';
  $('network').textContent = s.networkId;
  $('contract').textContent = short(s.contractAddress);
  $('contract').title = s.contractAddress;
  $('commitment').textContent = short(s.commitment);
  $('commitment').title = s.commitment;
}

function renderWallets(wallets: FoundWallet[], onPick: (w: FoundWallet) => void): void {
  const list = $('wallets');
  list.replaceChildren();
  for (const w of wallets) {
    const button = document.createElement('button');
    button.type = 'button';
    button.className = 'wallet';
    button.dataset.walletId = w.id;
    const icon = safeIcon(w.icon);
    if (icon !== undefined) {
      const img = document.createElement('img');
      img.src = icon;
      img.alt = '';
      button.append(img);
    }
    const label = document.createElement('span');
    // Text nodes only: wallet names are untrusted.
    label.textContent = `${w.name} (API ${w.apiVersion})`;
    button.append(label);
    button.addEventListener('click', () => onPick(w));
    list.append(button);
  }
}

async function fail(metis: Metis, code: FailureCode, message: string): Promise<void> {
  finished = true;
  show('error', message, code);
  $('wallets').replaceChildren();
  $('close-hint').hidden = false;
  try {
    await metis.failed(code, message);
  } catch (e) {
    $('status').textContent += ` (Metis didn't get this: ${e instanceof Error ? e.message : String(e)})`;
  }
}

async function run(metis: Metis, session: Session, wallet: FoundWallet): Promise<void> {
  if (busy || finished) return;
  busy = true;
  for (const b of document.querySelectorAll<HTMLButtonElement>('button.wallet')) b.disabled = true;
  const phase = (p: Phase, message: string) => {
    show('working', message, p);
    void metis.status(p, message);
  };
  let tracked: { api: ConnectedAPI; lastError: () => unknown } | undefined;
  try {
    phase('connecting', `Connecting to ${wallet.name}. Approve the connection in the wallet if it asks.`);
    let connected: ConnectedAPI;
    try {
      connected = await wallet.api.connect(session.networkId);
    } catch (e) {
      const c = classify(e);
      throw new PageError(c.code === 'INTERNAL' ? 'WALLET_ERROR' : c.code, `Connecting to ${wallet.name} failed: ${c.message}`, { cause: e });
    }
    tracked = trackWalletErrors(connected);
    const done = await notarize(tracked.api, session, metis, {
      phase,
      beforeSubmit: (s) => metis.submitting(s),
    });
    finished = true;
    await metis.done(done);
    show('done', `Notarized in block ${done.blockHeight}. Metis has recorded it. You can close this page.`);
    $('tx').textContent = done.txHash;
    $('result').hidden = false;
    $('close-hint').hidden = false;
  } catch (e) {
    console.error(e);
    const c = classify(e, tracked?.lastError());
    await fail(metis, c.code, c.message);
  } finally {
    busy = false;
  }
}

async function choose(metis: Metis, session: Session): Promise<void> {
  show('loading', 'Looking for Midnight wallets…');
  const { usable, skipped } = await discoverWallets(() => (window as { midnight?: unknown }).midnight);
  if (usable.length === 0) {
    const why = skipped.length > 0 ? ` Found but not usable: ${skipped.join('; ')}.` : '';
    show('no-wallet', `No Midnight wallet found in this browser.${why} Install Lace (with Midnight enabled), then check again.`, 'NO_WALLET');
    $('install').hidden = false;
    void metis.status('no-wallet', 'No Midnight wallet found in the browser');
    return;
  }
  $('install').hidden = true;
  show('choose', usable.length === 1 ? 'Notarize with this wallet:' : 'Choose a wallet:');
  renderWallets(usable, (w) => void run(metis, session, w));
}

async function main(): Promise<void> {
  const token = new URLSearchParams(location.search).get('token') ?? '';
  const metis = new Metis(location.origin, token);
  let session: Session;
  try {
    session = await metis.session();
  } catch (e) {
    finished = true;
    show('error', `${e instanceof Error ? e.message : String(e)}. Start Notarize again from Metis.`, 'NO_SESSION');
    return;
  }
  renderSession(session);
  addEventListener('pagehide', () => {
    if (!finished) metis.closed();
  });
  $('retry').addEventListener('click', () => void choose(metis, session));
  const tick = () => {
    if (finished) return;
    const left = Math.round((session.deadlineMs - Date.now()) / 1000);
    $('deadline').textContent = left > 0 ? `Metis waits ${Math.floor(left / 60)} min ${left % 60} s more.` : 'Metis has stopped waiting.';
    if (left > 0) setTimeout(tick, 1000);
  };
  tick();
  await choose(metis, session);
}

void main();
