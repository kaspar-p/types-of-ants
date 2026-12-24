#!/bin/bash

set -euo pipefail

echo "Starting service..."
exec /snap/bin/docker-compose \
  --project-name ant-data-silo \
  up \
  --no-build \
  --force-recreate \
  ant-data-silo \
  ant-data-silo-hand
