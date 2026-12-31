#!/bin/bash

set -euo pipefail

repository_root="$(git rev-parse --show-toplevel)"

export SECRETS_DIR="$repository_root/secrets/dev"
export IMAGE="ant-archive-db:dev"
export PERSIST_DIR="$repository_root/projects/ant-archive-db/database-files"
# Without an identity locally, the database serves without TLS: its directory is empty.
export TYPESOFANTS_TLS_DIR="$repository_root/dev-fs/tls/ant-archive-db"
mkdir -p "$TYPESOFANTS_TLS_DIR"

reset=false
for arg in "$@"; do
  if [[ "$arg" == "--reset" ]]; then
    reset=true
  fi
done

if [[ "$reset" == true ]]; then
  echo "Wiping $PERSIST_DIR..."
  rm -rf "$PERSIST_DIR"
fi

# ant-archive-db is built FROM ant-base-db, a local image.
hand_dir="$repository_root/projects/ant-archive-db/build/dev"
make -C "$repository_root/projects/ant-base-db" image hand HAND_OUTPUT_DIR="$hand_dir"
export ANT_DB_HAND="$hand_dir/ant-db-hand"

mo --fail-not-set "${repository_root}/projects/ant-archive-db/docker-compose.yml" > "/tmp/ant-archive-db.compose.yaml"

docker-compose \
  --project-directory "${repository_root}" \
  --file /tmp/ant-archive-db.compose.yaml \
  up \
  --build \
  --force-recreate \
  ant-archive-db \
  ant-archive-db-hand
