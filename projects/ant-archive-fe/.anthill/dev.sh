#!/bin/bash

set -euo pipefail

repository_root="$(git rev-parse --show-toplevel)"

# Next's servers, dev's and the standalone one, listen on PORT.
export PORT="$PRIMARY_PORT"

cd "$repository_root/projects/ant-archive-fe"

if [[ "${BUILD_MODE:-debug}" == release ]]; then
  # What's deployed: the Makefile's release build, a standalone server, run as its host runs it.
  export BUILD_OUTPUT_DIR="$repository_root/projects/ant-archive-fe/build/.dev-tmp"
  make release
  cd "$BUILD_OUTPUT_DIR"
  NODE_BIN="$(command -v node)"
  export NODE_BIN
  exec "$repository_root/projects/ant-archive-fe/.anthill/run.sh"
fi

npm ci
npm run dev
