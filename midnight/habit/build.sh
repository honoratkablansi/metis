#!/usr/bin/env bash
# Compile the H6 spike contracts (SPIKE.md) with full ZK keys:
#   habit.compact          -> managed/habit/           (SHA-256 leaves, the design)
#   habit_poseidon.compact -> managed/habit_poseidon/  (Poseidon leaves, for comparison)
#
#   ./build.sh          compile into managed/<name>/ and write the prover keys'
#                       hashes to managed/<name>/keys/provers.sha256
#   ./build.sh --check  compile into a temporary directory and fail if the
#                       result differs from managed/<name>/ in any byte
#
# Modelled on midnight/team/build.sh. Needs the `compact` tool with
# compiler 0.36.1 (`compact update 0.36.1`).
set -euo pipefail

COMPILER=0.36.1
NAMES=(habit habit_poseidon)
here="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
cd "$here"

compile() {
  # Relative source path: the source map records the path as given.
  compact compile "+$COMPILER" "$1.compact" "$2"
}

case "${1:-}" in
  "")
    for n in "${NAMES[@]}"; do
      rm -rf "managed/$n"
      compile "$n" "managed/$n"
      (cd "managed/$n/keys" && sha256sum -- *.prover > provers.sha256)
      echo "wrote $here/managed/$n"
    done
    ;;
  --check)
    tmp="managed/.check-$$"
    trap 'rm -rf "$tmp"' EXIT
    status=0
    for n in "${NAMES[@]}"; do
      rm -rf "$tmp"
      compile "$n" "$tmp" >/dev/null
      (cd "$tmp/keys" && sha256sum -- *.prover > provers.sha256)
      excl=()
      if ! ls "managed/$n/keys/"*.prover >/dev/null 2>&1; then
        excl=(-x '*.prover')
      fi
      if diff -r "${excl[@]}" "$tmp" "managed/$n"; then
        echo "managed/$n is reproducible with compiler $COMPILER"
      else
        echo "managed/$n differs from a fresh compile: run ./build.sh" >&2
        status=1
      fi
    done
    exit $status
    ;;
  *)
    echo "usage: $0 [--check]" >&2
    exit 2
    ;;
esac
