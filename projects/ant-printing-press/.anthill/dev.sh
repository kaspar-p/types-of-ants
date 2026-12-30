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
cargo build --profile "$profile" --bin ant-printing-press

# Only antworker005 has a printer, so dev's receipts go to a file.
mkdir -p "$PERSIST_DIR"
export ANT_PRINTING_PRESS_RECEIPTS="$PERSIST_DIR/receipts"

export BIN="$repository_root/target/$build_mode/ant-printing-press"
exec "$repository_root/projects/ant-printing-press/.anthill/run.sh"
