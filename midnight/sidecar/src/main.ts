// Metis Notarize sidecar: line-delimited JSON-RPC 2.0 on stdin/stdout.
//
// stdout carries protocol messages only; everything else (our logs, and any
// library that prints) goes to stderr. No sockets are opened for listening.
// The first request must be `init`, which carries the configuration and the
// wallet seed. The seed is never logged, written to disk or put in argv/env.
//
//   node dist/main.js [--artifacts <dir>]
//
// `--artifacts` points at the compiled notary contract (default: the copy
// next to this file, dist/notary/).

import { dirname, join, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';
import { handleLine, LineSplitter } from './rpc.js';
import { createService } from './service.js';
import { MidnightBackend } from './backend.js';

// Keep the real stdout for protocol messages and send every other write to stderr.
const protocolWrite = process.stdout.write.bind(process.stdout);
const toStderr = process.stderr.write.bind(process.stderr) as typeof process.stdout.write;
process.stdout.write = toStderr;
for (const level of ['log', 'info', 'debug', 'trace'] as const) {
  console[level] = console.error;
}

const log = (msg: string) => process.stderr.write(`[metis-sidecar] ${msg}\n`);

function artifactsDir(argv: string[]): string {
  const at = argv.indexOf('--artifacts');
  if (at >= 0) {
    const dir = argv[at + 1];
    if (!dir) {
      log('usage: main.js [--artifacts <dir>]');
      process.exit(2);
    }
    return resolve(dir);
  }
  return join(dirname(fileURLToPath(import.meta.url)), 'notary');
}

let pending = 0;
let inputClosed = false;
const send = (line: string) => protocolWrite(`${line}\n`);
// Notifications (no id): Metis reads them between answers, e.g. "submitted".
const notify = (method: string, params: Record<string, unknown>) => send(JSON.stringify({ jsonrpc: '2.0', method, params }));

const service = createService(new MidnightBackend(artifactsDir(process.argv.slice(2))), log, notify);

const maybeExit = () => {
  if (inputClosed && pending === 0) void service.close();
};

const splitter = new LineSplitter((line) => {
  pending++;
  handleLine(line, service.handlers, (err) => log(`unexpected error: ${err instanceof Error ? (err.stack ?? err.message) : String(err)}`))
    .then((out) => {
      if (out !== null) send(out);
    })
    .catch((err) => log(`failed to answer: ${String(err)}`))
    .finally(() => {
      pending--;
      maybeExit();
    });
});

process.stdin.setEncoding('utf8');
process.stdin.on('data', (chunk: string) => splitter.push(chunk));
process.stdin.on('end', () => {
  splitter.end();
  inputClosed = true;
  maybeExit();
});

// Metis went away (its end of a pipe closed): finish what's in flight and
// stop. Ignore further pipe errors so logging them can't loop.
process.stdout.on('error', () => void service.close());
process.stderr.on('error', () => {});

// Background failures inside the SDKs must not kill the process silently.
process.on('unhandledRejection', (reason) => log(`unhandled rejection: ${reason instanceof Error ? reason.message : String(reason)}`));
process.on('uncaughtException', (err) => log(`uncaught exception: ${err.stack ?? err.message}`));
for (const signal of ['SIGINT', 'SIGTERM'] as const) {
  process.on(signal, () => void service.close());
}

void service.closed.then(() => {
  // Let the last response reach the pipe, then go.
  protocolWrite('', () => process.exit(0));
});

log('ready; waiting for init on stdin');
