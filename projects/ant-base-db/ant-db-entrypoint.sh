#!/usr/bin/env bash

# Every typesofants database's entrypoint, ahead of Postgres's own. Compose mounts a database's
# secrets in /run/secrets from its host's systemd credentials, readable only by the ant user, so
# the migrations the image's first start runs, as Postgres's own user, can't read them there. As
# root, this copies them for that user into /dev/shm/secrets, in memory, where they read them.

set -Eeo pipefail
shopt -s nullglob

if [[ "$(id -u)" == 0 && -d /run/secrets ]]; then
  install -d -o postgres -g postgres -m 0700 /dev/shm/secrets
  for secret in /run/secrets/*; do
    install -o postgres -g postgres -m 0400 "$secret" /dev/shm/secrets/
  done
fi

# A database with an identity, its directory mounted as TYPESOFANTS_TLS_DIR, serves TLS from the
# hand's copies in ANT_DB_TLS_COPIES: Postgres refuses a key its own user doesn't own, and these are
# root's. It waits for them, the hand starting beside it.
if [[ -n "${TYPESOFANTS_TLS_DIR:-}" && -s "$TYPESOFANTS_TLS_DIR/cert.pem" ]]; then
  copies="${ANT_DB_TLS_COPIES:?ANT_DB_TLS_COPIES}"
  until [[ -s "$copies/cert.pem" && -s "$copies/key.pem" && -s "$copies/roots.pem" ]]; do
    echo "Waiting for the hand's copies of the identity in $copies..."
    sleep 1
  done
  set -- "$@" \
    -c ssl=on \
    -c "ssl_cert_file=$copies/cert.pem" \
    -c "ssl_key_file=$copies/key.pem" \
    -c "ssl_ca_file=$copies/roots.pem"
else
  # Without one, dev's, a client logs in with its password: see the file.
  set -- "$@" -c hba_file=/etc/postgresql/pg_hba.dev.conf
fi

exec /usr/local/bin/docker-entrypoint.sh "$@"
