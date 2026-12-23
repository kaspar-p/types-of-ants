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

PGPASSWORD="$(read_secret "$deploy_env" ant_data_farm_password)" psql \
  --host "$ANT_DATA_FARM_HOST" \
  --port "$ANT_DATA_FARM_PORT" \
  --username "$(read_secret "$deploy_env" ant_data_farm_user)" \
  --dbname "$(read_secret "$deploy_env" ant_data_farm_db)"
