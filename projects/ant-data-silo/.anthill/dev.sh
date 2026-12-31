#!/bin/bash

set -euo pipefail

repository_root="$(git rev-parse --show-toplevel)"

export SECRETS_DIR="$repository_root/secrets/dev"
export IMAGE="ant-data-silo:dev"
export PERSIST_DIR="$repository_root/projects/ant-data-silo/database-files"
# Without an identity locally, the database serves without TLS: its directory is empty.
export TYPESOFANTS_TLS_DIR="$repository_root/dev-fs/tls/ant-data-silo"
mkdir -p "$TYPESOFANTS_TLS_DIR"

# ant-data-silo is built FROM ant-base-db, a local image.
hand_dir="$repository_root/projects/ant-data-silo/build/dev"
make -C "$repository_root/projects/ant-base-db" image hand HAND_OUTPUT_DIR="$hand_dir"
export ANT_DB_HAND="$hand_dir/ant-db-hand"

mo --fail-not-set "${repository_root}/projects/ant-data-silo/docker-compose.yml" > "/tmp/ant-data-silo.compose.yaml"

docker-compose \
  --project-directory "${repository_root}" \
  --file /tmp/ant-data-silo.compose.yaml \
  up \
  --build \
  --force-recreate \
  ant-data-silo ant-data-silo-hand "${@:2}"
