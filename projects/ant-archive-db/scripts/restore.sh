#!/bin/bash

set -euo pipefail

if (( $# < 2 )); then
  echo "$0: <deployment environment> <backup filepath>
=== DANGER ===
  Entirely overwrites and wipes ant-archive-db based on a local SQL file!

Arguments:
  <deployment environment>: either 'dev', 'beta', or 'prod'
  <backup filepath>: The SQL of a backup, from \`ah tool ant-archive fetch-db-backup > file.sql\`
"
  exit 1
fi

deploy_env="$1"
backup_filepath="$2"

repository_root="$(git rev-parse --show-toplevel)"

# shellcheck disable=SC1091
source "$repository_root/scripts/lib.sh"

set +o allexport
# shellcheck disable=SC1090
source "$(deploy_env_filepath "$deploy_env")"
set -o allexport

if [[ ! -f "$backup_filepath" ]]; then
  echo "No such file: $backup_filepath" >> /dev/stderr
  exit 1
fi

# Found as connect.sh finds it, through `ah dev ant-matchmaker client`.
consul_res="$(curl --silent --fail http://localhost:9990/v1/catalog/service/ant-archive-db)"
ip="$(echo "$consul_res" | jq -r '.[0].Address')"
port="$(echo "$consul_res" | jq -r '.[0].ServicePort')"

echo "STARTING RESTORE TO [$deploy_env] ant-archive-db AT [$ip:$port] OF [$backup_filepath]" >> /dev/stderr
echo "ant-archive must be stopped: the dump drops the database, which refuses while it's connected." >> /dev/stderr

read -r -p "... THIS IS REALLY DANGEROUS, PROCEED? (Y/N): " answer

if [[ "$(tr '[:upper:]' '[:lower:]' <<< "$answer")" != "y" ]]; then
  echo "... EXITING" >> /dev/stderr
  exit 1
fi

echo "... RESTORING" >> /dev/stderr

# The dump is pg_dump --create --clean: it drops and creates the database, from template1.
PGPASSWORD="$(read_secret "$deploy_env" ant_archive_db_password)" psql \
  --host "$ip" \
  --port "$port" \
  --username "$(read_secret "$deploy_env" ant_archive_db_user)" \
  --dbname template1 \
  --file "$backup_filepath" \
  --echo-all \
  | tee -a "$backup_filepath-restore.log" >> /dev/stderr
