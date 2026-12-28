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

secret() {
  cat "$TYPESOFANTS_SECRET_DIR/$1.secret"
}

# How server.conf.ctmpl logs in to ant-notary-db.
database="$(secret ant_notary_db_db)"
user="$(secret ant_notary_db_user)"
password="$(secret ant_notary_db_password)"
export ANT_NOTARY_DATASTORE_LOGIN
# The quotes are libpq's, around each value in its connection string. Over loopback without TLS:
# ant-notary issues every certificate, its database's and its own, so it can't need one to reach its
# datastore (docs/design/2026-12-13-mtls.md, Postgres, without `NoTls`).
# shellcheck disable=SC2089
printf -v ANT_NOTARY_DATASTORE_LOGIN "dbname='%s' user='%s' password='%s' sslmode=disable" \
  "$database" "$user" "$password"

echo "Starting service..."
# consul-template follows ant-notary-db's registration, and starts spire-server again when it
# changes: spire-server reads its config only at start. LOOPBACK_HOST is this host as the process
# reaches it, 127.0.0.1, or the laptop as host.docker.internal from dev's container.
exec "${CONSUL_TEMPLATE_BIN:-./consul-template}" \
  -consul-addr "${LOOPBACK_HOST:-127.0.0.1}:$ANT_MATCHMAKER_HTTP_PORT" \
  -template "$config_dir/server.conf.ctmpl:$PERSIST_DIR/server.conf" \
  -exec "${SPIRE_SERVER_BIN:-./spire-server} run -config $PERSIST_DIR/server.conf -expandEnv" \
  -exec-kill-signal SIGTERM
