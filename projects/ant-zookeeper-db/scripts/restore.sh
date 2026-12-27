#!/bin/bash

set -euo pipefail

deploy_env="$1"
backup_filepath="$2"

repository_root="$(git rev-parse --show-toplevel)"

# shellcheck disable=SC1091
source "$repository_root/scripts/lib.sh"

set +o allexport
# shellcheck disable=SC1090
source "$(deploy_env_filepath "$deploy_env")"
set -o allexport

if [[ "$deploy_env" = 'prod' ]]; then
  echo "STOP" >> /dev/stderr
  exit 1
fi

if [[ ! -f "$backup_filepath" ]]; then
  echo "No such file: $backup_filepath" >> /dev/stderr
  exit 1
fi

echo "STARTING RESTORE TO [$deploy_env] OF [$backup_filepath]" >> /dev/stderr

read -r -p "... THIS IS REALLY DANGEROUS, PROCEED? (Y/N): " answer

if [[ "$(tr '[:upper:]' '[:lower:]' <<< "$answer")" != "y" ]]; then
  echo "... EXITING" >> /dev/stderr
  exit 1
fi

echo "... RESTORING" >> /dev/stderr 

address="$(consul_service_address "$deploy_env" ant-zookeeper-db)"
read -r ip port <<< "$address"

PGPASSWORD="$(read_secret "$deploy_env" ant_zookeeper_db_password)" psql \
  --host "$ip" \
  --port "$port" \
  --username "$(read_secret "$deploy_env" ant_zookeeper_db_user)" \
  --dbname template1 \
  --file "$backup_filepath" \
  --echo-all \
  | tee -a "$backup_filepath-restore.log" >> /dev/stderr 
