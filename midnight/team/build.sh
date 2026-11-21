#!/usr/bin/env bash
# Compile the team contract with full ZK keys (docs/TEAMS.md §3).
#
#   ./build.sh          compile into managed/team/ and write the prover keys'
#                       hashes to managed/team/keys/provers.sha256
#   ./build.sh --check  compile into a temporary directory and fail if the
#                       result differs from managed/team/ in any byte
#
# Committed: the generated code, ZKIR, verifier keys (2 KB each) and
# provers.sha256. Not committed: the prover keys (11-23 MB each, 151 MB in
# all, see .gitignore). Metis builds the verifier keys and ZKIR in, and
# downloads a prover key when it first needs it, checked against the pinned
# hash (docs/TEAMS.md §3.3). Compilation is deterministic: the same
# compiler gives the same bytes, keys included. Needs the `compact` tool
# with compiler 0.36.1 (`compact update 0.36.1`).
set -euo pipefail

COMPILER=0.36.1
here="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
cd "$here"

compile() {
  # Run from this directory with a relative source path: the source map
  # records the path as given.
  compact compile "+$COMPILER" team.compact "$1"
}

case "${1:-}" in
  "")
    rm -rf managed/team
    compile managed/team
    (cd managed/team/keys && sha256sum -- *.prover > provers.sha256)
    echo "wrote $here/managed/team"
    ;;
  --check)
    # A sibling of managed/team: the source map's sourceRoot is relative
    # to the output directory, so it must sit at the same depth.
    tmp="managed/.check-$$"
    trap 'rm -rf "$tmp"' EXIT
    compile "$tmp" >/dev/null
    (cd "$tmp/keys" && sha256sum -- *.prover > provers.sha256)
    # Prover keys aren't committed: compare them only when present.
    excl=()
    if ! ls managed/team/keys/*.prover >/dev/null 2>&1; then
      excl=(-x '*.prover')
    fi
    if diff -r "${excl[@]}" "$tmp" managed/team; then
      echo "managed/team is reproducible with compiler $COMPILER"
    else
      echo "managed/team differs from a fresh compile: run ./build.sh and commit the result" >&2
      exit 1
    fi
    ;;
  *)
    echo "usage: $0 [--check]" >&2
    exit 2
    ;;
esac
