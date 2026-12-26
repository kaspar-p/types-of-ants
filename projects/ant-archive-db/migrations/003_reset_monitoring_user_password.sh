#!/bin/bash

set -euo pipefail

DB_USER_FILEPATH="${1:-/dev/shm/secrets/ant_archive_db_user}"
DB_NAME_FILEPATH="${2:-/dev/shm/secrets/ant_archive_db_db}"
MONITORING_PASSWORD_FILEPATH="${3:-/dev/shm/secrets/ant_db_monitoring_password}"
# ant-zookeeper passes the database's host and port. The image's first start passes none: its
# temporary server listens only on the local socket, so no host means that socket.
HOST="${4:-}"
PORT="${5:-5432}"
CONNECTION=(--port "$PORT")
if [[ -n "$HOST" ]]; then
  CONNECTION+=(--host "$HOST")
fi

echo "Reading monitoring password..."
MONITORING_PW="$(cat "$MONITORING_PASSWORD_FILEPATH")"

MIGRATION="
BEGIN;

ALTER USER monitoring WITH PASSWORD '$MONITORING_PW';
INSERT INTO migration (migration_label) VALUES ('reset-monitoring-user-pw');

COMMIT;
"

echo "Resetting monitoring user's password..."
psql -c "$MIGRATION" \
  "${CONNECTION[@]}" \
  --username "$(cat "$DB_USER_FILEPATH")" \
  --dbname "$(cat "$DB_NAME_FILEPATH")"
