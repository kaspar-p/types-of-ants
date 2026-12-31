#!/bin/bash

set -euo pipefail

repository_root="$(git rev-parse --show-toplevel)"

export SECRETS_DIR="$repository_root/secrets/dev"
export IMAGE="ant-data-farm:dev"
export PERSIST_DIR="$repository_root/projects/ant-data-farm/database-files"
# Without an identity locally, the database serves without TLS: its directory is empty.
export TYPESOFANTS_TLS_DIR="$repository_root/dev-fs/tls/ant-data-farm"
mkdir -p "$TYPESOFANTS_TLS_DIR"

# ant-data-farm is built FROM ant-base-db, a local image.
hand_dir="$repository_root/projects/ant-data-farm/build/dev"
make -C "$repository_root/projects/ant-base-db" image hand HAND_OUTPUT_DIR="$hand_dir"
export ANT_DB_HAND="$hand_dir/ant-db-hand"

mo --fail-not-set "${repository_root}/projects/ant-data-farm/docker-compose.yml" > "/tmp/ant-data-farm.compose.yaml"

docker-compose \
  --project-directory "${repository_root}" \
  --file /tmp/ant-data-farm.compose.yaml \
  up \
  --build \
  --force-recreate \
  ant-data-farm ant-data-farm-hand "${@:2}"
