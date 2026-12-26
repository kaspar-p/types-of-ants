#!/bin/bash

set -euo pipefail

mkdir -p "$PERSIST_DIR/data"

secret() {
  cat "$TYPESOFANTS_SECRET_DIR/$1.secret"
}

# ant-notary-db is on this host, reached over loopback, so the datastore never waits on a
# certificate ant-notary signs. In dev, ant-notary runs in a container and the database on the
# laptop, which it reaches as host.docker.internal.
export ANT_NOTARY_DATASTORE="host=${ANT_NOTARY_DB_HOST:-127.0.0.1} port=$ANT_NOTARY_DB_PORT dbname='$(secret ant_notary_db_db)' user='$(secret ant_notary_db_user)' password='$(secret ant_notary_db_password)' sslmode=disable"

echo "Starting service..."
exec "${SPIRE_SERVER_BIN:-./spire-server}" run -config "${CONFIG_DIR:-.}/server.conf" -expandEnv
