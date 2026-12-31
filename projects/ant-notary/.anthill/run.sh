#!/bin/bash

set -euo pipefail

config_dir="${CONFIG_DIR:-.}"

mkdir -p "$PERSIST_DIR/data"
# The admin API's socket is in admin/, in the ant user's group: `ah tool notary` and ant-zookeeper
# run spire-server over SSH as ant, without sudo. The setgid bit gives the socket spire-server makes
# there that group, and spire-server makes it 0770. Dev's container has no ant, and only root.
group=root
getent group ant >/dev/null && group=ant
install -d -m 2770 -g "$group" "$PERSIST_DIR/admin"
chgrp "$group" "$PERSIST_DIR/admin"

# ant-notary-db's unix socket, which ant-notary logs in through as its owner, postgres, without a
# password or TLS:
# ant-notary issues every certificate, its database's and its own, so it can't need one to reach
# its datastore, and only what shares the database's host reaches the socket
# (docs/design/2026-12-13-mtls.md, Postgres). On a host, it's in ant-notary-db's PERSIST_DIR,
# beside this one; dev's container has it mounted as ANT_NOTARY_DB_SOCKET.
socket="${ANT_NOTARY_DB_SOCKET:-$(dirname "$PERSIST_DIR")/ant-notary-db/socket}"
export ANT_NOTARY_DATASTORE_LOGIN
# The quotes are libpq's, around each value in its connection string. 5432 is the port inside the
# database's container, which names its socket.
# shellcheck disable=SC2089
printf -v ANT_NOTARY_DATASTORE_LOGIN \
  "host='%s' port=5432 dbname=typesofants user=postgres sslmode=disable" "$socket"

# Where server.conf's metrics listen: loopback, behind ant-bouncer. Dev's container sets it to listen
# where Docker publishes from.
export METRICS_HOST="${METRICS_HOST:-127.0.0.1}"

echo "Starting service..."
exec "${SPIRE_SERVER_BIN:-./spire-server}" run -config "$config_dir/server.conf" -expandEnv
