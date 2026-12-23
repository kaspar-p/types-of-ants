#!/bin/bash

set -euo pipefail

deploy_env="$1"

repository_root="$(git rev-parse --show-toplevel)"

# shellcheck disable=SC1091
source "$repository_root/scripts/lib.sh"

set +o allexport
# shellcheck disable=SC1090
source "$(deploy_env_filepath "$deploy_env")"
set -o allexport

consul_res="$(curl http://localhost:9990/v1/catalog/service/ant-archive-db)"
ip="$(echo "$consul_res" | jq -r '.[0].Address')"
port="$(echo "$consul_res" | jq -r '.[0].ServicePort')"

PGPASSWORD="$(read_secret "$deploy_env" ant_archive_db_password)" psql \
  --host "$ip" \
  --port "$port" \
  --username "$(read_secret "$deploy_env" ant_archive_db_user)" \
  --dbname "$(read_secret "$deploy_env" ant_archive_db_db)"
