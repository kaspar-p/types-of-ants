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

backup_datetime="$(date "+%Y-%m-%d-%H-%M")"

backup_file="backups/${deploy_env}/${backup_datetime}-backup.sql"
mkdir -p "$(dirname "$backup_file")"

export_database_login "$deploy_env" ant-zookeeper-db

pg_dump \
  --create \
  --clean \
  --if-exists \
  --serializable-deferrable \
  --file "backups/${deploy_env}/${backup_datetime}-typesofants.bak.sql"
