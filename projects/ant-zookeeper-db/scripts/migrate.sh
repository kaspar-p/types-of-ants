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

current_highest_migration="$(
  PGPASSWORD="$(read_secret "$deploy_env" ant_zookeeper_db_password)" psql \
  --host "$ANT_ZOOKEEPER_DB_HOST" \
  --port "$ANT_ZOOKEEPER_DB_PORT" \
  --username "$(read_secret "$deploy_env" ant_zookeeper_db_user)" \
  --dbname "$(read_secret "$deploy_env" ant_zookeeper_db_db)" \
  --tuples-only \
  --no-align \
  --command='select max(migration_seq) from migration;'
)"

migrations_root="$repository_root/projects/ant-zookeeper-db/migrations"
for filename in "$migrations_root"/*; do
  migration_num="$(basename "$filename" | cut -d '_' -f 1 | cut -d '-' -f 1)"
  if [ "$migration_num" -le "$current_highest_migration" ]; then
    echo "... skipping $filename" >> /dev/stderr
    continue
  fi

  echo "... applying $filename" >> /dev/stderr
  PGPASSWORD="$(read_secret "$deploy_env" ant_zookeeper_db_password)" psql \
  --host "$ANT_ZOOKEEPER_DB_HOST" \
  --port "$ANT_ZOOKEEPER_DB_PORT" \
  --username "$(read_secret "$deploy_env" ant_zookeeper_db_user)" \
  --dbname "$(read_secret "$deploy_env" ant_zookeeper_db_db)" \
  --file "$filename" \
  --echo-all >> /dev/stderr
done
