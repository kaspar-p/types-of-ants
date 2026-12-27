#!/bin/bash

set -euo pipefail

echo "Starting service..."
exec /snap/bin/docker-compose \
  --project-name ant-notary-db \
  up \
  --no-build \
  --force-recreate \
  ant-notary-db \
  ant-notary-db-hand
