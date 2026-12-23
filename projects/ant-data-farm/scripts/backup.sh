#!/bin/bash

set -euo pipefail

if (( $# < 1 )); then
  echo "$0: <deployment environment>
Saves a backup file from a remote database locally!
  
Arguments:
  <deployment environment>: either 'dev', 'beta', or 'prod'"
  exit 1
fi

deploy_env="$1"

repository_root="$(git rev-parse --show-toplevel)"

# shellcheck disable=SC1091
source "$repository_root/scripts/lib.sh"

set +o allexport
# shellcheck disable=SC1090
source "$(deploy_env_filepath "$deploy_env")"
set -o allexport

backup_datetime="$(date "+%Y-%m-%d-%H-%M")"

backup_file="backups/${deploy_env}/${backup_datetime}-backup.sql"
mkdir -p "$(dirname "$backup_file")"

dbname="$(read_secret "$deploy_env" ant_data_farm_db)"

output_file="backups/${deploy_env}/${backup_datetime}-${dbname}.bak.sql"

PGPASSWORD="$(read_secret "$deploy_env" ant_data_farm_password)" pg_dump \
  --host "$ANT_DATA_FARM_HOST" \
  --port "$ANT_DATA_FARM_PORT" \
  --username "$(read_secret "$deploy_env" ant_data_farm_user)" \
  --dbname "$dbname" \
  --create \
  --clean \
  --if-exists \
  --serializable-deferrable \
  --file "$output_file"

echo "$output_file"
