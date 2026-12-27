#!/bin/bash

set -euo pipefail

repository_root="$(git rev-parse --show-toplevel)"

export SECRETS_DIR="$repository_root/secrets/dev"
export VERSION="dev"
export PERSIST_DIR="$repository_root/projects/ant-data-silo/database-files"

# ant-data-silo is built FROM ant-base-db, a local image.
make -C "$repository_root/projects/ant-base-db" image

mo --fail-not-set "${repository_root}/projects/ant-data-silo/docker-compose.yml" > "/tmp/ant-data-silo.compose.yaml"

docker-compose \
  --project-directory "${repository_root}" \
  --file /tmp/ant-data-silo.compose.yaml \
  up \
  --build \
  --force-recreate \
  ant-data-silo ant-data-silo-hand "${@:2}"
