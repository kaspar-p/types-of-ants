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

db() {
  PGPASSWORD="$(read_secret "$deploy_env" ant_zookeeper_db_password)" psql \
    --host "$ip" \
    --port "$port" \
    --username "$(read_secret "$deploy_env" ant_zookeeper_db_user)" \
    --dbname "$(read_secret "$deploy_env" ant_zookeeper_db_db)" \
    --set ON_ERROR_STOP=1 \
    "$@"
}

# How many migrations are applied, N, after checking the records say so, as ant-zookeeper's
# database_migration step does: numbered 1..N, and the next one recorded given N + 1. Otherwise
# "the files above N" would be the wrong ones, like when a failed insert spent a sequence value.
applied() {
  local count distinct lo hi next
  IFS='|' read -r count distinct lo hi next < <(db --tuples-only --no-align --command="
    select count(*), count(distinct migration_seq), coalesce(min(migration_seq), 1),
           coalesce(max(migration_seq), 0),
           (select case when is_called then last_value + 1 else last_value end
            from migration_migration_seq_seq)
    from migration;")
  if [[ "$distinct" != "$count" || "$lo" != 1 || "$hi" != "$count" ]]; then
    echo "the $count migrations applied aren't numbered 1..$count (they run $lo..$hi), renumber them in table migration" >&2
    exit 1
  fi
  if [[ "$next" != $((count + 1)) ]]; then
    echo "migration's sequence would record the next migration as $next, not $((count + 1)): select setval('migration_migration_seq_seq', $count)" >&2
    exit 1
  fi
  echo "$count"
}

applied_before="$(applied)"
expected=$((applied_before + 1))
last=""

migrations_root="$repository_root/projects/ant-zookeeper-db/migrations"
for filename in "$migrations_root"/*; do
  migration_num=$((10#$(basename "$filename" | cut -d '_' -f 1 | cut -d '-' -f 1)))
  if [ "$migration_num" -le "$applied_before" ]; then
    echo "... skipping $filename" >> /dev/stderr
    continue
  fi
  if [ "$migration_num" -ne "$expected" ]; then
    echo "$filename would be applied as migration $expected: the migrations after $applied_before aren't numbered on without a gap" >&2
    exit 1
  fi

  echo "... applying $filename" >> /dev/stderr
  db --file "$filename" --echo-all >> /dev/stderr
  last="$migration_num"
  expected=$((expected + 1))
done

if [[ -n "$last" ]]; then
  applied_after="$(applied)"
  if [[ "$applied_after" != "$last" ]]; then
    echo "applying through migration $last left $applied_after recorded: each migration records itself in table migration" >&2
    exit 1
  fi
fi
