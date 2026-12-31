#!/bin/bash

# SPIRE has no macOS build: dev runs the release that deploys, through its own run.sh, in an Ubuntu
# container like the hosts. Consul and ant-notary are on the laptop, which the container reaches as
# host.docker.internal. Without systemd in the container, it identifies no workload.

set -euo pipefail

repository_root="$(git rev-parse --show-toplevel)"
project_dir="$repository_root/projects/ant-notary-agent"

case "$(docker info --format '{{.Architecture}}')" in
  aarch64 | arm64) arch=arm64 ;;
  x86_64 | amd64) arch=amd64 ;;
  *) echo "no SPIRE build for docker's architecture" >&2 && exit 1 ;;
esac

build="$PERSIST_DIR/build"
make -s -C "$project_dir" release HASHICORP_ARCH="$arch" BUILD_OUTPUT_DIR="$build"
install -m 755 "$project_dir/.anthill/run.sh" "$build/run.sh"

# What `ah tool notary join` does for a host: a single-use token, until the agent has its own
# certificate.
mkdir -p "$PERSIST_DIR/persist/join"
# Docker listens on ant-notary's published port before spire-server does: `ah dev` saw it
# listening, so wait until spire-server itself answers.
until docker exec ant-notary-dev /service/spire-server healthcheck -socketPath /persist/admin/api.sock \
  >/dev/null 2>&1; do
  sleep 1
done
if [[ ! -f "$PERSIST_DIR/persist/data/agent-data.json" ]]; then
  docker exec ant-notary-dev /service/spire-server token generate \
    -spiffeID spiffe://typesofants.org/node/dev -ttl 600 -socketPath /persist/admin/api.sock |
    awk '{print $2}' >"$PERSIST_DIR/persist/join/join_token"
fi

docker rm -f ant-notary-agent-dev >/dev/null 2>&1 || true
exec docker run --rm --name ant-notary-agent-dev \
  -p "127.0.0.1:$METRICS_PORT:$METRICS_PORT" -e METRICS_HOST=0.0.0.0 \
  -v "$build:/service:ro" -v "$TYPESOFANTS_SECRET_DIR:/secrets:ro" -v "$PERSIST_DIR/persist:/persist" \
  -w /service \
  -e METRICS_PORT -e PERSIST_DIR=/persist -e TYPESOFANTS_SECRET_DIR=/secrets \
  -e ANT_MATCHMAKER_HTTP_PORT -e LOOPBACK_HOST=host.docker.internal \
  ubuntu:22.04 ./run.sh
