#!/bin/bash

# Runs ant-notary-db's image as dev does, without an identity, with its secrets as files, and checks
# its migrations: they all run on the first start, the monitoring user logs in over TCP with its
# password, as dev's pg_hba lets it, and a table
# named join_tokens, as SPIRE creates it at ant-notary's first start, has its token column marked
# sensitive in the same statement, so ant-data-silo never streams it. Another table isn't.

set -euo pipefail

tests_dir="$(cd "$(dirname "$0")" && pwd)"
project_dir="$(cd "$tests_dir/.." && pwd)"

run_id="ant-notary-db-test-$$"
work="$(mktemp -d)"
cleanup() {
  docker rm -f "$run_id" >/dev/null 2>&1 || true
  docker rmi "$run_id" >/dev/null 2>&1 || true
  docker volume rm "$run_id" >/dev/null 2>&1 || true
  rm -rf "$work"
}
trap cleanup EXIT

fail() {
  echo "FAIL: $*" >&2
  exit 1
}

echo "building ant-notary-db" >&2
make -s -C "$project_dir/../ant-base-db" image >&2
docker build -q -t "$run_id" "$project_dir" >/dev/null

printf typesofants >"$work/ant_notary_db_db"
printf notary-q7x2k9 >"$work/ant_notary_db_user"
printf test-password >"$work/ant_notary_db_password"
printf monitoring-password >"$work/ant_db_monitoring_password"
# As a host's systemd credentials are, which Compose mounts: readable only by the ant user, not
# by Postgres's own user in the image. A volume, since a bind mount's owner on macOS is its own.
docker volume create "$run_id" >/dev/null
docker run --rm -v "$work:/from:ro" -v "$run_id:/secrets" --entrypoint sh "$run_id" \
  -c 'cp /from/* /secrets/ && chown 1000:1000 /secrets/* && chmod 0400 /secrets/*'

docker run -d --name "$run_id" -v "$run_id:/run/secrets:ro" \
  -e POSTGRES_DB_FILE=/run/secrets/ant_notary_db_db -e POSTGRES_USER_FILE=/run/secrets/ant_notary_db_user \
  -e POSTGRES_PASSWORD_FILE=/run/secrets/ant_notary_db_password "$run_id" >/dev/null

# Through the socket, which lets anyone in, as the hand logs in.
psql() { docker exec "$run_id" psql -U notary-q7x2k9 -d typesofants -tAc "$1"; }
migrations="$(ls "$project_dir/migrations" | wc -l | tr -d ' ')"
# The image's first start runs the migrations on a temporary server, on its socket only, then
# starts the real one: listening on 127.0.0.1 means it's done.
for _ in $(seq 1 150); do
  docker exec "$run_id" pg_isready -q -h 127.0.0.1 2>/dev/null &&
    [[ "$(psql "select count(*) from migration" 2>/dev/null)" == "$migrations" ]] && break
  sleep 0.2
done
[[ "$(psql "select count(*) from migration")" == "$migrations" ]] ||
  fail "not all $migrations migrations ran: $(docker logs "$run_id" 2>&1 | tail -20)"

docker exec -e PGPASSWORD=monitoring-password "$run_id" \
  psql -h 127.0.0.1 -U monitoring -d typesofants -tAc 'select 1' >/dev/null ||
  fail "the monitoring user can't log in with its password"

comment() {
  psql "select coalesce(col_description('public.$1'::regclass, attnum), '') from pg_attribute
    where attrelid = 'public.$1'::regclass and attname = 'token'"
}
psql "create table join_tokens (token text primary key, expiry bigint)" >/dev/null
[[ "$(comment join_tokens)" == sensitive* ]] ||
  fail "join_tokens.token isn't marked sensitive: [$(comment join_tokens)]"

psql "create table registered_entries (token text)" >/dev/null
[[ -z "$(comment registered_entries)" ]] || fail "another table's token column was marked too"

echo "ok" >&2
