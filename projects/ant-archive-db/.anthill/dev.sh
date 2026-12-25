#!/bin/bash

set -euo pipefail

repository_root="$(git rev-parse --show-toplevel)"

export SECRETS_DIR="$repository_root/secrets/dev"
export VERSION="dev"
export PERSIST_DIR="$repository_root/projects/ant-archive-db/database-files"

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
make -C "$repository_root/projects/ant-base-db" image

mo "${repository_root}/projects/ant-zookeeper/dev-fs/dev-fs/envs/docker-compose.yml" > "/tmp/ant-archive-db.compose.yaml"

docker-compose \
  --project-directory "${repository_root}" \
  --file /tmp/ant-archive-db.compose.yaml \
  up \
  --build \
  --force-recreate \
  ant-archive-db \
  ant-archive-db-hand
