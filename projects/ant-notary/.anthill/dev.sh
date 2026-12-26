#!/bin/bash

# SPIRE has no macOS build: dev runs the release that deploys, through its own run.sh, in an Ubuntu
# container like the hosts.

set -euo pipefail

repository_root="$(git rev-parse --show-toplevel)"
project_dir="$repository_root/projects/ant-notary"

case "$(docker info --format '{{.Architecture}}')" in
  aarch64 | arm64) arch=arm64 ;;
  x86_64 | amd64) arch=amd64 ;;
  *) echo "no SPIRE build for docker's architecture" >&2 && exit 1 ;;
esac

build="$PERSIST_DIR/build"
make -s -C "$project_dir" release HASHICORP_ARCH="$arch" BUILD_OUTPUT_DIR="$build"
install -m 755 "$project_dir/.anthill/run.sh" "$build/run.sh"

docker rm -f ant-notary-dev >/dev/null 2>&1 || true
# Its state is in a Docker volume, not under PERSIST_DIR: spire-server can't make its API's unix
# socket on a macOS directory mounted into the container, and stops serving without saying why.
# ant-notary-agent's dev container joins this one's network, where ant-notary is 127.0.0.1 as
# Consul has it: so its metrics port is published here too.
exec docker run --rm --name ant-notary-dev \
  -p "$PORT:$PORT" -p "$METRICS_PORT:$METRICS_PORT" -p "$ANT_NOTARY_AGENT_METRICS_PORT:$ANT_NOTARY_AGENT_METRICS_PORT" \
  -v "$build:/service:ro" -v "$TYPESOFANTS_SECRET_DIR:/secrets:ro" -v ant-notary-dev:/persist \
  -w /service \
  -e PORT -e METRICS_PORT -e PERSIST_DIR=/persist -e TYPESOFANTS_SECRET_DIR=/secrets \
  -e ANT_NOTARY_DB_PORT -e ANT_NOTARY_DB_HOST=host.docker.internal \
  ubuntu:22.04 ./run.sh
