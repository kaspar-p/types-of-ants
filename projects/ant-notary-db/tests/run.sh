#!/bin/bash

# Runs ant-notary-db's image as dev does, without an identity, and checks its migrations: they all
# run on the first start, leaving no monitoring login, as the exporter logs in by its certificate,
# and a table
# named join_tokens, as SPIRE creates it at ant-notary's first start, has its token column marked
# sensitive in the same statement, so ant-data-silo never streams it. Another table isn't.

set -euo pipefail

tests_dir="$(cd "$(dirname "$0")" && pwd)"
project_dir="$(cd "$tests_dir/.." && pwd)"

run_id="ant-notary-db-test-$$"
cleanup() {
  docker rm -f "$run_id" >/dev/null 2>&1 || true
  docker rmi "$run_id" >/dev/null 2>&1 || true
}
trap cleanup EXIT

fail() {
  echo "FAIL: $*" >&2
  exit 1
}

echo "building ant-notary-db" >&2
make -s -C "$project_dir/../ant-base-db" image >&2
docker build -q -t "$run_id" "$project_dir" >/dev/null

# As its docker-compose.yml starts it.
docker run -d --name "$run_id" -e POSTGRES_DB=typesofants -e POSTGRES_HOST_AUTH_METHOD=trust \
  "$run_id" >/dev/null

# Through the socket, which lets anyone in, as the hand logs in.
psql() { docker exec "$run_id" psql -U postgres -d typesofants -tAc "$1"; }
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

[[ "$(psql "select count(*) from pg_roles where rolname = 'monitoring'")" == 0 ]] ||
  fail "the monitoring login is still there"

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
