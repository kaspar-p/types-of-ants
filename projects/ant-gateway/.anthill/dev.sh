#!/bin/bash

set -euo pipefail

repository_root="$(git rev-parse --show-toplevel)"

export SECRETS_DIR="$repository_root/secrets/dev"
export VERSION="dev"
export IMAGE="ant-gateway:dev"
export PERSIST_DIR="$repository_root/projects/ant-gateway/dev-fs"
# Without an identity locally, no route proxies over TLS or asks for a certificate: its directory
# is empty.
export TYPESOFANTS_TLS_DIR="$repository_root/dev-fs/tls/ant-gateway"
mkdir -p "$TYPESOFANTS_TLS_DIR"

mo --fail-not-set "${repository_root}/projects/ant-gateway/docker-compose.yml" > "/tmp/ant-gateway.compose.yaml"

docker-compose \
  --project-directory "${repository_root}" \
  --file /tmp/ant-gateway.compose.yaml \
  up \
  --build \
  --force-recreate \
  ant-gateway "${@:2}"
