# Every typesofants database is built FROM this image, the local ant-base-db:<the Postgres version
# below>, so a database and its hand run the same Postgres binaries. The digest
# pins the release: pgautoupgrade rebuilds its tags in place.
FROM pgautoupgrade/pgautoupgrade:18.7-trixie@sha256:ec7c71e15fc161ea3a5dadce4408aeb6361b5d4b2cbfd1565e1b3b009d4838ef

# Set by buildx for the platform: arm64, where every database runs.
ARG TARGETARCH
COPY build/${TARGETARCH}/ant-db-hand /usr/local/bin/ant-db-hand

# The hand's working directory, its Compose service's working_dir: ant_library's logs want a .env
# there, empty since Compose sets its environment, and write their files under it. Postgres's own
# WORKDIR is left alone.
RUN mkdir -p /var/lib/ant-db-hand && touch /var/lib/ant-db-hand/.env

# Who logs in how, every database's, and dev's, without an identity: see the files.
COPY pg_hba.conf pg_hba.dev.conf /etc/postgresql/

# Copies the secrets where the first start's migrations, run as Postgres's user, can read them, and
# serves TLS once the hand has copied the database's identity.
COPY ant-db-entrypoint.sh /usr/local/bin/ant-db-entrypoint.sh
ENTRYPOINT ["/usr/local/bin/ant-db-entrypoint.sh"]

# Every database's server settings, ant-library-test's SERVER_SETTINGS too, so tests run what
# production runs. Each database streams to ant-data-silo (docs/design/2026-12-24-data-silo.md):
# - wal_level=logical, for ant-data-silo's subscription to decode its changes.
# - max_slot_wal_keep_size, the most WAL a slot keeps for a subscriber that has stopped reading:
#   past it, the slot is given up and the silo copies the database again, instead of the WAL
#   filling its host's disk.
# - track_commit_timestamp, so ant-data-silo's changelog has each change's commit time.
# - hba_file, the image's pg_hba.conf, in place of the one the first start wrote into PGDATA.
CMD ["postgres", "-c", "wal_level=logical", "-c", "max_slot_wal_keep_size=2GB", "-c", "track_commit_timestamp=on", "-c", "hba_file=/etc/postgresql/pg_hba.conf"]
