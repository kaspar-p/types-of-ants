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

exec /usr/local/bin/docker-entrypoint.sh "$@"
