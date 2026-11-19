#!/usr/bin/env bash
# Run the midnight-node-toolkit Docker image as if it were a local binary, so
# `metis notarize --toolkit` can drive it (docs/NOTARIZE.md, option E).
#
#   TOOLKIT_DOCKER_MOUNTS="/abs/dir1 /abs/dir2" toolkit-docker.sh <toolkit args>
#
# The image brings its own toolkit-js and Node; TOOLKIT_JS_PATH is not passed
# in. Development only: the seed reaches `docker run` as an argument, like it
# reaches the native toolkit.
#
# - The current directory and every directory in TOOLKIT_DOCKER_MOUNTS are
#   mounted at the same path, so absolute paths in the arguments work.
# - Host networking, so the container reaches a devnet on 127.0.0.1 (works
#   with rootless Docker here; the containers have no internet, and need none).
# - Runs the toolkit directly as the container's root, which rootless Docker
#   maps to the calling user, so the files it writes stay yours.
# - The ZK parameters for in-process proving come from the host cache
#   (MIDNIGHT_PP, else ~/.cache/midnight/zk-params), read-only: the container
#   can't download them.
set -euo pipefail

# latest-main of 2026-11-19 (toolkit 3.0.0, git ea5b729714ad). Unlike the 2.1.101
# release, it proves Compact 0.36 circuits (ZKIR v3) in-process and has toolkit-js for 0.36.
image="${TOOLKIT_IMAGE:-midnightntwrk/midnight-node-toolkit@sha256:b24a57fff99e68b752669ff4b008a8ae1d73d9d7aed38b86a538eab3c3cb22da}"
params="${MIDNIGHT_PP:-${XDG_CACHE_HOME:-$HOME/.cache}/midnight/zk-params}"

mounts=(-v "$PWD:$PWD")
for dir in ${TOOLKIT_DOCKER_MOUNTS:-}; do
  mounts+=(-v "$dir:$dir")
done

exec docker run --rm --network host \
  --entrypoint /midnight-node-toolkit \
  -e MN_FETCH_CACHE -e MN_LEDGER_CACHE_DB -e COMPACTC_VERSION -e NO_COLOR \
  -v "$params:/.cache/midnight/zk-params:ro" \
  "${mounts[@]}" -w "$PWD" \
  "$image" "$@"
