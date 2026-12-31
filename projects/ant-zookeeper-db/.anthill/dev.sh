#!/bin/bash

set -euo pipefail

repository_root="$(git rev-parse --show-toplevel)"

export SECRETS_DIR="$repository_root/secrets/dev"
export VERSION="dev"
export IMAGE="ant-zookeeper-db:dev"
export PERSIST_DIR="$repository_root/projects/ant-zookeeper-db/database-files"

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

# ant-zookeeper-db is built FROM ant-base-db, a local image.
make -C "$repository_root/projects/ant-base-db" image

# Write the rendered file into the repo root so relative build contexts resolve correctly.
cd "${repository_root}"
mo --fail-not-set "projects/ant-zookeeper-db/docker-compose.yml" > compose.dev.ant-zookeeper-db.yaml

docker-compose \
  --project-directory "${repository_root}" \
  --file compose.dev.ant-zookeeper-db.yaml \
  up \
  --build \
  --force-recreate \
  ant-zookeeper-db
