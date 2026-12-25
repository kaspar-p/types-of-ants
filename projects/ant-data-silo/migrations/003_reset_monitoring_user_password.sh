#!/bin/bash

set -euo pipefail

DB_USER_FILEPATH="${1:-/run/secrets/ant_data_silo_user}"
DB_NAME_FILEPATH="${2:-/run/secrets/ant_data_silo_db}"
MONITORING_PASSWORD_FILEPATH="${3:-/run/secrets/ant_db_monitoring_password}"
# ant-zookeeper passes the database's host and port. The image's first start passes none, and
# runs this as postgres, which can't read a host's secrets (root's, 0400): it's left to
# ant-zookeeper's database_migration step, which runs it next with the secrets. Nothing comes
# after it, so the migrations stay numbered 1..N.
HOST="${4:-}"
PORT="${5:-5432}"
if [[ -z "$HOST" ]]; then
  echo "Leaving the monitoring user's password to ant-zookeeper's database_migration step"
  exit 0
fi
CONNECTION=(--host "$HOST" --port "$PORT")

echo "Reading monitoring password..."
MONITORING_PW="$(cat "$MONITORING_PASSWORD_FILEPATH")"

echo "Resetting monitoring user's password..."

MIGRATION="
BEGIN;

ALTER USER monitoring WITH PASSWORD '$MONITORING_PW';
INSERT INTO migration (migration_label) VALUES ('reset-monitoring-user-pw');

COMMIT;
"

psql -c "$MIGRATION" \
  "${CONNECTION[@]}" \
  --username "$(cat "$DB_USER_FILEPATH")" \
  --dbname "$(cat "$DB_NAME_FILEPATH")"
