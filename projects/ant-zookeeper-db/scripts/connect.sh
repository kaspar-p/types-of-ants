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

address="$(consul_service_address "$deploy_env" ant-zookeeper-db)"
read -r ip port <<< "$address"

PGPASSWORD="$(read_secret "$deploy_env" ant_zookeeper_db_password)" psql \
  --host "$ip" \
  --port "$port" \
  --username "$(read_secret "$deploy_env" ant_zookeeper_db_user)" \
  --dbname "$(read_secret "$deploy_env" ant_zookeeper_db_db)"
