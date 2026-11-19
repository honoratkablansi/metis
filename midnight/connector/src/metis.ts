// The page's side of the conversation with Metis: the session it was opened
// for, and the reports it sends back (docs/NOTARIZE.md, Option D).
//
// Every request carries the one-time token in the `X-Metis-Token` header.
// Metis also checks the Host and Origin headers, so only this page, served by
// this Metis on this port, can talk to it.

/** What Metis wants notarized, from `GET /session`. */
export type Session = {
  /** Network the wallet must be connected to (`undeployed`, `preview`, …). */
  networkId: string;
  /** Notary contract address, hex. */
  contractAddress: string;
  /** The 32-byte commitment, hex. The snapshot and salt never leave Metis. */
  commitment: string;
  /** Always `notarize`. */
  circuitId: string;
  /** Task content or project name, for the page's heading. */
  title: string;
  /** `task` or `project`. */
  kind: string;
  /** When Metis stops waiting (ms since the epoch). */
  deadlineMs: number;
};

/** Stable failure codes the page reports; Metis records them in the row. */
export const FailureCodes = [
  'NO_WALLET',
  'REJECTED',
  'WRONG_NETWORK',
  'NO_FUNDS',
  'DISCONNECTED',
  'ALREADY_NOTARIZED',
  'NO_CONTRACT',
  'WALLET_ERROR',
  'NETWORK',
  'TX_FAILED',
  'INTERNAL',
] as const;
export type FailureCode = (typeof FailureCodes)[number];

/** A failure the page understood, with a sentence for the user. */
export class PageError extends Error {
  constructor(
    readonly code: FailureCode,
    message: string,
    options?: { cause?: unknown },
  ) {
    super(message, options);
    this.name = 'PageError';
  }
}

export type Submitting = { txHash: string; txId: string };
export type Done = Submitting & { blockHeight: number; blockHash?: string; blockTimeMs?: number };

export type Fetch = (input: string, init?: RequestInit) => Promise<Response>;

export class Metis {
  constructor(
    /** The page's origin, e.g. `http://127.0.0.1:41234`. */
    readonly origin: string,
    readonly token: string,
    private readonly fetchFn: Fetch = (input, init) => fetch(input, init),
  ) {}

  /** `fetch` for `path` on Metis, token attached. */
  get(path: string): Promise<Response> {
    return this.fetchFn(new URL(path, this.origin).href, { headers: { 'X-Metis-Token': this.token }, cache: 'no-store' });
  }

  async session(): Promise<Session> {
    const r = await this.get('/session');
    if (!r.ok) throw new PageError('INTERNAL', await refusal(r, 'Metis did not give this page a session'));
    return (await r.json()) as Session;
  }

  status(phase: string, message: string): Promise<void> {
    return this.post('/status', { phase, message }).catch(() => undefined);
  }

  /** Sent after balancing, before the wallet submits: Metis then knows the transaction even if the page closes. */
  submitting(s: Submitting): Promise<void> {
    return this.post('/submitting', s);
  }

  done(d: Done): Promise<void> {
    return this.post('/done', d);
  }

  failed(code: FailureCode, message: string): Promise<void> {
    return this.post('/failed', { code, message });
  }

  /** The page is going away. `keepalive` lets the request outlive it. */
  closed(): void {
    void this.post('/closed', {}, true).catch(() => undefined);
  }

  private async post(path: string, body: unknown, keepalive = false): Promise<void> {
    const r = await this.fetchFn(new URL(path, this.origin).href, {
      method: 'POST',
      headers: { 'Content-Type': 'application/json', 'X-Metis-Token': this.token },
      body: JSON.stringify(body),
      keepalive,
      cache: 'no-store',
    });
    if (!r.ok) throw new PageError('INTERNAL', await refusal(r, `Metis refused ${path}`));
  }
}

async function refusal(r: Response, what: string): Promise<string> {
  const text = (await r.text().catch(() => '')).trim().slice(0, 200);
  return `${what} (HTTP ${r.status}${text ? `: ${text}` : ''})`;
}
