// Copy the compiled notary contract (midnight/contract/managed/notary) into
// dist/notary. Its generated JavaScript imports @midnight-ntwrk/compact-runtime,
// which then resolves to this package's node_modules.
import { cpSync, rmSync } from 'node:fs';
import { dirname, join } from 'node:path';
import { fileURLToPath } from 'node:url';

const root = join(dirname(fileURLToPath(import.meta.url)), '..');
const from = join(root, '..', 'contract', 'managed', 'notary');
const to = join(root, 'dist', 'notary');
rmSync(to, { recursive: true, force: true });
cpSync(from, to, { recursive: true });
console.log(`copied ${from} -> ${to}`);
