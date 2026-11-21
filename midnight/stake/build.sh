#!/usr/bin/env bash
# Compile the habit stake contract with full ZK keys (docs/HABITS.md §9.4).
#
#   ./build.sh                compile into managed/habit_stake/ and write the prover
#                             keys' hashes to managed/habit_stake/keys/provers.sha256
#   ./build.sh --check        compile into a temporary directory and fail if the
#                             result differs from managed/habit_stake/ in any byte
#   ./build.sh --dev          the devnet-only variant: the same source with a
#                             180 s week and a 240 s minimum grace period
#                             (habit_stake_dev.compact, generated), compiled into
#                             managed/habit_stake_dev/. Only for end-to-end runs on
#                             a local devnet, where real weeks can't be waited out;
#                             Metis refuses it on any other network.
#   ./build.sh --dev --check  the same check for the devnet variant
#
# Committed: the generated code, ZKIR, verifier keys (2 KB each) and
# provers.sha256. Not committed: the prover keys (see .gitignore and
# FINDINGS.md for sizes). As for the team contract, Metis would build the
# verifier keys and ZKIR in and fetch a prover key when it first needs it,
# checked against the pinned hash (docs/TEAMS.md §3.3). Compilation is
# deterministic: the same compiler gives the same bytes, keys included. Needs the `compact` tool
# with compiler 0.36.1 (`compact update 0.36.1`).
set -euo pipefail

COMPILER=0.36.1
here="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
cd "$here"

src=habit_stake.compact
name=habit_stake
flag=
if [ "${1:-}" = "--dev" ]; then
  shift
  src=habit_stake_dev.compact
  name=habit_stake_dev
  flag=" --dev"
  # Same lines, two constants changed; fail if either isn't found.
  sed -e '/pure circuit WEEK_SECS()/,/}/ s/return 604800;/return 180;/' \
      -e '/pure circuit MIN_GRACE_SECS()/,/}/ s/return 3600;/return 240;/' \
      habit_stake.compact > "$src"
  grep -q 'return 180;' "$src" && grep -q 'return 240;' "$src" || {
    echo "couldn't substitute the devnet constants into $src" >&2
    exit 1
  }
  [ "$(wc -l < "$src")" = "$(wc -l < habit_stake.compact)" ]
fi

compile() {
  # Run from this directory with a relative source path: the source map
  # records the path as given.
  compact compile "+$COMPILER" "$src" "$1"
}

case "${1:-}" in
  "")
    rm -rf "managed/$name"
    compile "managed/$name"
    (cd "managed/$name/keys" && sha256sum -- *.prover > provers.sha256)
    echo "wrote $here/managed/$name"
    ;;
  --check)
    # A sibling of managed/$name: the source map's sourceRoot is relative
    # to the output directory, so it must sit at the same depth.
    tmp="managed/.check-$$"
    trap 'rm -rf "$tmp"' EXIT
    compile "$tmp" >/dev/null
    (cd "$tmp/keys" && sha256sum -- *.prover > provers.sha256)
    # Prover keys aren't committed: compare them only when present.
    excl=()
    if ! ls "managed/$name"/keys/*.prover >/dev/null 2>&1; then
      excl=(-x '*.prover')
    fi
    if diff -r "${excl[@]}" "$tmp" "managed/$name"; then
      echo "managed/$name is reproducible with compiler $COMPILER"
    else
      echo "managed/$name differs from a fresh compile: run ./build.sh$flag and commit the result" >&2
      exit 1
    fi
    ;;
  *)
    echo "usage: $0 [--dev] [--check]" >&2
    exit 2
    ;;
esac
