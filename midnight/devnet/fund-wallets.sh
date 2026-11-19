#!/usr/bin/env bash
# Fund new test wallets on the local devnet and register them for DUST.
#
#   ./fund-wallets.sh [--out wallets.json] [--names A,B,C] [--amount 10000] [...]
#
# Uses the dev preset's pre-funded genesis wallet (seed 00…01). Wallets
# already in the output file are reused and topped up, not replaced. One
# transaction at a time. The output file holds seeds (mode 0600): devnet only.
# All options are passed to midnight/sidecar/dist/devnet-fund.js (see its header).
set -euo pipefail
here="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
sidecar="$here/../sidecar"

[ -d "$sidecar/node_modules" ] || (cd "$sidecar" && npm ci --no-fund --no-audit)
(cd "$sidecar" && npm run build --silent >/dev/null)

args=("$@")
[[ " ${args[*]} " == *" --out "* ]] || args+=(--out "$here/wallets.json")
[[ " ${args[*]} " == *" --names "* ]] || args+=(--names A)
exec node "$sidecar/dist/devnet-fund.js" "${args[@]}"
