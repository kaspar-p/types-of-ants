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
cargo build --profile "$profile" --bin ant-on-the-web

# The version it reports, which a package carries in manifest.json (anthill's build.rs): the number
# of commits, as packaging counts them. It's read from the directory it runs in.
printf '{"commit_number":"%s"}' "$(git -C "$repository_root" rev-list --count HEAD)" \
  >"$repository_root/projects/ant-on-the-web/manifest.json"

export BIN="$repository_root/target/$build_mode/ant-on-the-web"
exec "$repository_root/projects/ant-on-the-web/.anthill/run.sh"
