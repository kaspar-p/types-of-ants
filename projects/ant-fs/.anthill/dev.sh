#!/bin/bash

set -euo pipefail

repository_root="$(git rev-parse --show-toplevel)"

# `ah dev --release` builds what's deployed; cargo calls its default profile dev and its directory
# debug.
build_mode="${BUILD_MODE:-debug}"
profile=dev
if [[ "$build_mode" == release ]]; then
  profile=release
fi
cargo build --profile "$profile" --bin ant-fs

export BIN="$repository_root/target/$build_mode/ant-fs"
exec "$repository_root/projects/ant-fs/.anthill/run.sh"
