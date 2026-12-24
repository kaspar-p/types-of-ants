#!/bin/bash

set -euo pipefail

repository_root="$(git rev-parse --show-toplevel)"

cd "$repository_root/projects/ant-zookeeper-fe"

npm ci
if [[ "${BUILD_MODE:-debug}" == release ]]; then
  # Next.js's production build and server.
  npm run build
  exec npm run start
fi
npm run dev
