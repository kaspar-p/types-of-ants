#!/bin/bash

set -euo pipefail

repository_root="$(git rev-parse --show-toplevel)"
secrets_dir="$repository_root/secrets/dev"

# Use the embedded PG binaries if psql isn't already in PATH
if ! command -v psql &>/dev/null; then
  export PATH="$repository_root/build/pgtmp/18.3.0/bin:$PATH"
fi

# `ah dev --release` builds what's deployed; cargo calls its default profile dev and its directory
# debug.
build_mode="${BUILD_MODE:-debug}"
profile=dev
if [[ "$build_mode" == release ]]; then
  profile=release
fi
cargo build --profile "$profile" --bin ant-archive

# Seed the dev database with a KEK, client, buckets, and storage node.
# Idempotent — safe to re-run.
DEV_BEARER_TOKEN="dev-bearer-token"
TOKEN_HASH=$(printf '%s' "$DEV_BEARER_TOKEN" | openssl dgst -sha256 -binary | base64)

# shellcheck disable=SC1091
source "$repository_root/scripts/lib.sh"
db="$(consul_service_address dev ant-archive-db)"
read -r db_address db_port <<< "$db"

PGPASSWORD="$(cat "$secrets_dir/ant_archive_db_password.secret")" \
psql \
  --host="$db_address" \
  --port="$db_port" \
  --username="$(cat "$secrets_dir/ant_archive_db_user.secret")" \
  --dbname="$(cat "$secrets_dir/ant_archive_db_db.secret")" \
  --no-psqlrc \
  <<SQL
insert into archive_kek_version (kek_id, is_active)
values ('kek-dev', true)
on conflict (kek_id) do nothing;

insert into archive_storage_node (storage_node_id, host_id, is_active, capacity_bytes, protocol)
values ('sn-dev', 'local-node1', true, 64000000000, 'http')
on conflict (storage_node_id) do nothing;

insert into archive_client (client_id, client_name, token_hash)
values ('client-dev', 'dev', '$TOKEN_HASH')
on conflict (client_id) do nothing;

-- ant-archive-fe reads every bucket and node as the dev client.
update archive_client
set capability_can_read_all_metadata = true
where client_id = 'client-dev';

insert into archive_bucket (bucket_id, client_id, is_default, read_policy)
values ('b-dev', 'client-dev', true, 'private')
on conflict (bucket_id) do nothing;

insert into archive_bucket (bucket_id, client_id, is_default, read_policy)
values ('b-public', 'client-dev', false, 'public')
on conflict (bucket_id) do nothing;
SQL

echo "Dev database seeded. Bearer token: $DEV_BEARER_TOKEN"

# Dev runs one ant-archive-storage, so each chunk is one copy on it.
export ANT_ARCHIVE_REPLICATION_FACTOR=1

export BIN="$repository_root/target/$build_mode/ant-archive"
exec "$repository_root/projects/ant-archive/.anthill/run.sh"
