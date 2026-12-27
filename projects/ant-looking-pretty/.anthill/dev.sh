#!/bin/bash

set -euo pipefail

repository_root="$(git rev-parse --show-toplevel)"

# Next's servers, dev's and the standalone one, listen on PORT.
export PORT="$PRIMARY_PORT"

cd "$repository_root/projects/ant-looking-pretty"

if [[ "${BUILD_MODE:-debug}" == release ]]; then
  # What's deployed: the Makefile's release build, a standalone server, run as its host runs it.
  # The environment is read as it builds, into the pages, and as it runs.
  export NEXT_PUBLIC_TYPESOFANTS_ENV=dev
  # Its build id, as `ah build` names it: the commit's first 8 characters.
  commit_sha="$(git -C "$repository_root" rev-parse --short=8 HEAD)"
  export commit_sha
  export BUILD_OUTPUT_DIR="$repository_root/projects/ant-looking-pretty/build/.dev-tmp"
  make release
  cd "$BUILD_OUTPUT_DIR"
  NODE_BIN="$(command -v node)"
  export NODE_BIN
  exec "$repository_root/projects/ant-looking-pretty/.anthill/run.sh"
fi

npm ci
npm run dev
