#!/bin/bash

set -euo pipefail

if (( $# < 2 )); then
  echo "$0: <deployment environment> <backup filepath>
=== DANGER ===
  Entirely overwrites and wipes the target database based on a local SQL file!

Arguments:
  <deployment environment>: either 'dev', 'beta', or 'prod'
  <backup filepath>: The path to the SQL pg_dump file that was output from the ./backup.sh script  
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

# if [[ "$deploy_env" = 'prod' ]]; then
#   echo "STOP" >> /dev/stderr
#   exit 1
# fi

if [[ ! -f "$backup_filepath" ]]; then
  echo "No such file: $backup_filepath" >> /dev/stderr
  exit 1
fi
check_psql_reads_dump "$backup_filepath"

echo "STARTING RESTORE TO [$deploy_env] OF [$backup_filepath]" >> /dev/stderr

read -r -p "... THIS IS REALLY DANGEROUS, PROCEED? (Y/N): " answer

if [[ "$(tr '[:upper:]' '[:lower:]' <<< "$answer")" != "y" ]]; then
  echo "... EXITING" >> /dev/stderr
  exit 1
fi

echo "... RESTORING" >> /dev/stderr 

address="$(consul_service_address "$deploy_env" ant-data-farm)"
read -r ip port <<< "$address"

PGPASSWORD="$(read_secret "$deploy_env" ant_data_farm_password)" psql \
  --host "$ip" \
  --port "$port" \
  --username "$(read_secret "$deploy_env" ant_data_farm_user)" \
  --dbname template1 \
  --set ON_ERROR_STOP=1 \
  --file "$backup_filepath" \
  --echo-all \
  | tee -a "$backup_filepath-restore.log" >> /dev/stderr 
