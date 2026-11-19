#!/usr/bin/env bash
# Compile the notary contract with full ZK keys (docs/NOTARIZE.md §3).
#
#   ./build.sh          compile into managed/notary/ (the committed artifacts)
#   ./build.sh --check  compile into a temporary directory and fail if the
#                       result differs from managed/notary/ in any byte
#
# The sidecar loads managed/notary/ at run time, so the artifacts are
# committed. Compilation is deterministic: the same compiler gives the same
# bytes, keys included. Needs the `compact` tool with compiler 0.36.1
# (`compact update 0.36.1`).
set -euo pipefail

COMPILER=0.36.1
here="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
cd "$here"

compile() {
  # Run from this directory with a relative source path: the source map
  # records the path as given.
  compact compile "+$COMPILER" notary.compact "$1"
}

case "${1:-}" in
  "")
    rm -rf managed/notary
    compile managed/notary
    echo "wrote $here/managed/notary"
    ;;
  --check)
    # A sibling of managed/notary: the source map's sourceRoot is relative
    # to the output directory, so it must sit at the same depth.
    tmp="managed/.check-$$"
    trap 'rm -rf "$tmp"' EXIT
    compile "$tmp" >/dev/null
    if diff -r "$tmp" managed/notary; then
      echo "managed/notary is reproducible with compiler $COMPILER"
    else
      echo "managed/notary differs from a fresh compile: run ./build.sh and commit the result" >&2
      exit 1
    fi
    ;;
  *)
    echo "usage: $0 [--check]" >&2
    exit 2
    ;;
esac
