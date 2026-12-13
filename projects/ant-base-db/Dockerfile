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
