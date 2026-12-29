#!/bin/bash

# Runs ant-base-db's image as every database's docker-compose.yml does, without an identity, as
# dev's, and checks its entrypoint renames a database made before every database was named
# typesofants and owned by postgres: its owner is renamed, its data kept, its first start's database
# renamed and another one, like ant-data-silo's for a source, left alone. Starting it again changes
# nothing, and a new database is named and owned the same from its first start. One of an older
# Postgres, like ant-zookeeper-db's 17, is renamed before pgautoupgrade upgrades it, which logs in as
# postgres. Dev's clients log in as postgres over TCP without a password.

set -euo pipefail

tests_dir="$(cd "$(dirname "$0")" && pwd)"
project_dir="$(cd "$tests_dir/.." && pwd)"

run_id="ant-base-db-test-$$"
cleanup() {
  docker rm -f "$run_id" >/dev/null 2>&1 || true
  docker volume rm "$run_id" "$run_id-new" "$run_id-17" >/dev/null 2>&1 || true
}
trap cleanup EXIT

fail() {
  echo "FAIL: $*" >&2
  exit 1
}

echo "building ant-base-db" >&2
make -s -C "$project_dir" image >&2
image="ant-base-db:$(sed -n 's/^FROM pgautoupgrade\/pgautoupgrade:\([0-9.]*\)-.*/\1/p' "$project_dir/Dockerfile")"

pgdata=/var/lib/postgresql/data/

# Waits for the container's server to take TCP connections as `user` in `database`: a minute, as
# pgautoupgrade's upgrade takes most of one.
wait_for() {
  local user="$1" database="$2"
  for _ in $(seq 1 300); do
    docker exec "$run_id" psql -h 127.0.0.1 -U "$user" -d "$database" -tAc 'select 1' >/dev/null 2>&1 &&
      return 0
    sleep 0.2
  done
  fail "$database never took $user: $(docker logs "$run_id" 2>&1 | tail -20)"
}

# As every docker-compose.yml starts a database, without an identity.
start() {
  docker run -d --name "$run_id" -v "$1:$pgdata" -e PGDATA="$pgdata" \
    -e POSTGRES_DB=typesofants -e POSTGRES_HOST_AUTH_METHOD=trust "$image" >/dev/null
}

stop() {
  docker stop "$run_id" >/dev/null
  docker rm "$run_id" >/dev/null
}

psql() { docker exec "$run_id" psql -U postgres -d typesofants -tAc "$1"; }

# A database as one was made before: its owner and first database named in its secrets, a
# database made after, as ant-data-silo makes one for each source, and a logical replication slot,
# ant-data-silo's in every source, with which Postgres starts only at wal_level=logical.
docker volume create "$run_id" >/dev/null
docker run -d --name "$run_id" -v "$run_id:$pgdata" -e PGDATA="$pgdata" \
  -e POSTGRES_USER=old-owner -e POSTGRES_PASSWORD=old-password -e POSTGRES_DB=ant_data_silo \
  --entrypoint docker-entrypoint.sh "$image" postgres -c wal_level=logical >/dev/null
wait_for old-owner ant_data_silo
docker exec "$run_id" psql -U old-owner -d ant_data_silo -tAc \
  "create table kept (ant text); insert into kept values ('ant-1')" >/dev/null
docker exec "$run_id" psql -U old-owner -d ant_data_silo -tAc \
  "select pg_create_logical_replication_slot('ant_data_silo', 'pgoutput')" >/dev/null
docker exec "$run_id" psql -U old-owner -d ant_data_silo -tAc "create database ant_data_farm" >/dev/null
stop

start "$run_id"
wait_for postgres typesofants
[[ "$(psql "select ant from kept")" == ant-1 ]] || fail "the data wasn't kept"
[[ "$(psql "select tableowner from pg_tables where tablename = 'kept'")" == postgres ]] ||
  fail "the table's owner isn't postgres"
[[ "$(psql "select string_agg(datname, ',' order by datname) from pg_database where not datistemplate")" == \
  ant_data_farm,postgres,typesofants ]] || fail "databases: $(psql "select string_agg(datname, ',') from pg_database")"
[[ "$(psql "select slot_name from pg_replication_slots")" == ant_data_silo ]] || fail "the slot wasn't kept"
[[ "$(psql "select count(*) from pg_roles where rolname in ('old-owner', 'ant_owner_rename')")" == 0 ]] ||
  fail "roles left: $(psql "select string_agg(rolname, ',') from pg_roles where rolname !~ '^pg_'")"
stop

start "$run_id"
wait_for postgres typesofants
[[ "$(psql "select ant from kept")" == ant-1 ]] || fail "starting again lost the data"
docker logs "$run_id" 2>&1 | grep -q Renaming && fail "starting again renamed something"
stop

docker volume create "$run_id-new" >/dev/null
start "$run_id-new"
wait_for postgres typesofants
[[ "$(psql "select rolname from pg_roles where oid = 10")" == postgres ]] ||
  fail "a new database's owner isn't postgres"
stop

docker volume create "$run_id-17" >/dev/null
docker run -d --name "$run_id" -v "$run_id-17:$pgdata" -e PGDATA="$pgdata" \
  -e POSTGRES_USER=old-owner -e POSTGRES_PASSWORD=old-password -e POSTGRES_DB=typesofants \
  postgres:17 >/dev/null
wait_for old-owner typesofants
docker exec "$run_id" psql -U old-owner -d typesofants -tAc \
  "create table kept (ant text); insert into kept values ('ant-17')" >/dev/null
stop
start "$run_id-17"
wait_for postgres typesofants
[[ "$(psql "select ant from kept")" == ant-17 ]] || fail "the upgrade lost the data"
[[ "$(psql "show server_version_num")" == "$(docker run --rm --entrypoint sh "$image" -c 'echo $PG_MAJOR')"* ]] ||
  fail "not upgraded: $(psql "show server_version")"

echo "ok" >&2
