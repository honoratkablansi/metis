// Finding the Midnight wallets a browser offers: each one puts an InitialAPI
// under `window.midnight[<uuid>]` (DApp Connector API 4.x).

import type { InitialAPI } from '@midnightntwrk/dapp-connector-api';

export type FoundWallet = {
  /** The key under `window.midnight`. */
  id: string;
  name: string;
  rdns: string;
  icon: string;
  apiVersion: string;
  api: InitialAPI;
};

/** API major version this page speaks. */
export const API_MAJOR = 4;

/**
 * The usable wallets in `midnight` (the value of `window.midnight`), sorted by
 * name. An entry without `connect`, or of another major API version, is
 * skipped: it may be an older wallet that this page can't drive.
 */
export function listWallets(midnight: unknown): { usable: FoundWallet[]; skipped: string[] } {
  const usable: FoundWallet[] = [];
  const skipped: string[] = [];
  if (midnight === null || typeof midnight !== 'object') return { usable, skipped };
  for (const [id, value] of Object.entries(midnight as Record<string, unknown>)) {
    if (value === null || typeof value !== 'object') continue;
    const w = value as Partial<InitialAPI>;
    const name = typeof w.name === 'string' && w.name.trim() !== '' ? w.name.trim() : id;
    if (typeof w.connect !== 'function') {
      skipped.push(`${name}: no connect()`);
      continue;
    }
    const version = typeof w.apiVersion === 'string' ? w.apiVersion : '';
    if (Number.parseInt(version, 10) !== API_MAJOR) {
      skipped.push(`${name}: DApp Connector API ${version || 'unknown'} (this page needs ${API_MAJOR}.x)`);
      continue;
    }
    usable.push({
      id,
      name,
      rdns: typeof w.rdns === 'string' ? w.rdns : '',
      icon: typeof w.icon === 'string' ? w.icon : '',
      apiVersion: version,
      api: w as InitialAPI,
    });
  }
  usable.sort((a, b) => a.name.localeCompare(b.name) || a.id.localeCompare(b.id));
  return { usable, skipped };
}

/**
 * Wallet extensions may inject after the page starts, so look a few times
 * before saying there is none.
 */
export async function discoverWallets(
  read: () => unknown,
  { waitMs = 2500, stepMs = 250 }: { waitMs?: number; stepMs?: number } = {},
): Promise<{ usable: FoundWallet[]; skipped: string[] }> {
  const until = Date.now() + waitMs;
  for (;;) {
    const found = listWallets(read());
    if (found.usable.length > 0 || Date.now() >= until) return found;
    await new Promise((r) => setTimeout(r, stepMs));
  }
}

/**
 * An icon URL that is safe to put in an `<img src>`: `data:image/…` or
 * `https:`. Anything else (`javascript:`, …) is dropped.
 */
export function safeIcon(icon: string): string | undefined {
  if (/^data:image\/(png|svg\+xml|jpeg|gif|webp);/i.test(icon)) return icon;
  try {
    return new URL(icon).protocol === 'https:' ? icon : undefined;
  } catch {
    return undefined;
  }
}
