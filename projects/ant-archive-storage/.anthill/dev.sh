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
cargo build --profile "$profile" --bin ant-archive-storage

export BIN="$repository_root/target/$build_mode/ant-archive-storage"
exec "$repository_root/projects/ant-archive-storage/.anthill/run.sh"
