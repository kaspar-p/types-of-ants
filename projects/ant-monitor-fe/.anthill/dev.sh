#!/bin/bash

set -euo pipefail

repository_root="$(git rev-parse --show-toplevel)"

set -o allexport
# shellcheck disable=SC1091
source "$repository_root/secrets/dev/build.cfg"
set +o allexport

export SECRETS_DIR="$repository_root/secrets/dev"
export VERSION=dev
export IMAGE="ant-monitor-fe:dev"
export PERSIST_DIR="$repository_root/projects/ant-monitor-fe/dev-persist"
# The datasources read an identity's files, which dev's plain HTTP never presents: a throwaway one.
export TYPESOFANTS_TLS_DIR="$repository_root/dev-fs/tls/ant-monitor-fe"
mkdir -p "$TYPESOFANTS_TLS_DIR"
if [[ ! -f "$TYPESOFANTS_TLS_DIR/cert.pem" ]]; then
  openssl req -x509 -newkey ec -pkeyopt ec_paramgen_curve:P-256 -nodes -days 3650 \
    -subj /CN=service.ant-monitor-fe.dev -keyout "$TYPESOFANTS_TLS_DIR/key.pem" \
    -out "$TYPESOFANTS_TLS_DIR/cert.pem" 2>/dev/null
fi

compose_file="/tmp/ant-monitor-fe-compose.yaml"
mo --fail-not-set "${repository_root}/projects/ant-monitor-fe/docker-compose.yml" > "$compose_file"

docker-compose \
  --project-directory "${repository_root}" \
  --file "$compose_file" \
  up \
  --build \
  --force-recreate \
  ant-monitor-fe "${@:2}"