#!/usr/bin/env bash

# Every typesofants database's entrypoint, ahead of Postgres's own.

set -Eeo pipefail

# Every database is named typesofants and owned by postgres, ant_library::db's DATABASE and OWNER,
# as Postgres's first start makes them from docker-compose.yml. One made before, with a name and an
# owner of its own, is renamed here, before the server starts: in single-user mode, where nothing
# else is connected and the session is the owner's whatever its name. The owner is renamed from a
# role made for it, as Postgres refuses to rename the session's own; the second session drops that
# role, which the first can't. Its database is the oldest one, the first start's: ant-data-silo
# makes one of its own for each source after. A data directory of an older Postgres is renamed by
# that version's own server, which pgautoupgrade's image keeps for its upgrades, before its
# pg_upgrade logs in to it as postgres. Single-user mode takes the server's own settings, the
# CMD's after "postgres": a database with a logical replication slot, like every source of
# ant-data-silo's, refuses to start below its wal_level=logical.
settings=()
[[ "${1:-}" == postgres ]] && settings=("${@:2}")
single_user() {
  gosu postgres "$postgres" --single -D "$PGDATA" "${settings[@]}" postgres
}

single_user_value() {
  single_user <<<"$1" | sed -n 's/^[[:space:]]*1: [a-z_]* = "\(.*\)".*/\1/p'
}

# A new database has no PG_VERSION yet, and its first start makes it as every database is.
version="$(cat "$PGDATA/PG_VERSION" 2>/dev/null || true)"
postgres="/usr/local-pg$version/bin/postgres"
if [[ "$(id -u)" == 0 && -n "$version" && -x "$postgres" ]]; then
  owner="$(single_user_value "select rolname from pg_roles where oid = 10;")"
  if [[ "$owner" != postgres ]]; then
    echo "Renaming the owner, $owner, to postgres..."
    single_user >/dev/null <<'SQL'
create role ant_owner_rename superuser;
set session authorization ant_owner_rename;
do $$ begin execute format('alter role %I rename to postgres', (select rolname from pg_roles where oid = 10)); end $$;
SQL
    single_user >/dev/null <<<"drop role ant_owner_rename;"
  fi

  database="$(single_user_value "select datname from pg_database where not datistemplate and datname <> 'postgres' and not exists (select from pg_database where datname = 'typesofants') order by oid limit 1;")"
  if [[ -n "$database" ]]; then
    echo "Renaming the database, $database, to typesofants..."
    single_user >/dev/null <<<"alter database \"$database\" rename to typesofants;"
  fi

  [[ "$(single_user_value "select rolname from pg_roles where oid = 10;")" == postgres ]] ||
    { echo "The owner is still $owner, not postgres" >&2; exit 1; }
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
  # Without one, dev's, a client logs in as the owner without a password: see the file.
  set -- "$@" -c hba_file=/etc/postgresql/pg_hba.dev.conf
fi

exec /usr/local/bin/docker-entrypoint.sh "$@"
