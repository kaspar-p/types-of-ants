#!/bin/bash

# The image scripts/docker-publish.sh publishes for nodes outside the network reports the version
# it was built as in its build_info, as the fleet's own nodes do: their owners pull it by hand, and
# the dashboards tell which build each runs. Builds the image from the binary in build/release for
# docker's own architecture (`ah build ant-archive-storage --arch <arch>` makes it), runs it and
# reads its metrics.

set -euo pipefail

tests_dir="$(cd "$(dirname "$0")" && pwd)"
project_root="$(cd "$tests_dir/.." && pwd)"
repository_root="$(cd "$project_root/../.." && pwd)"

case "$(docker info --format '{{.Architecture}}')" in
  aarch64 | arm64) docker_platform=linux/arm64 arch=aarch64 ;;
  x86_64 | amd64) docker_platform=linux/amd64 arch=x86_64 ;;
  *) echo "no test for docker's architecture" >&2 && exit 1 ;;
esac

run_id="archive-storage-image-test-$$"
version="1-2026-01-01-00-00-test"
work="$(mktemp -d)"
cleanup() {
  docker rm -f "$run_id" >/dev/null 2>&1 || true
  docker rmi "$run_id" >/dev/null 2>&1 || true
  rm -rf "$work"
}
trap cleanup EXIT

docker build --quiet \
  --build-context "root=$repository_root" \
  --build-arg "TARGET=$docker_platform" \
  --build-arg "ARCH=$arch" \
  --build-arg "VERSION=$version" \
  --tag "$run_id" \
  "$project_root" >/dev/null

touch "$work/ant_archive_storage_auth.secret"
docker run --detach --name "$run_id" --publish 127.0.0.1::3254 \
  --env PRIMARY_PORT=3253 --env PERSIST_DIR=/app/persist-dir --env TYPESOFANTS_SECRET_DIR=/run/secrets \
  --volume "$work:/run/secrets:ro" "$run_id" >/dev/null
metrics="http://$(docker port "$run_id" 3254/tcp)/metrics"

for _ in $(seq 1 50); do
  curl -sf "$metrics" >"$work/metrics" && break
  sleep 0.2
done

if ! grep -qF "ant_archive_storage_build_info{version=\"$version\"} 1" "$work/metrics"; then
  echo "FAIL: built as $version, the image reports:" >&2
  grep build_info "$work/metrics" >&2 || docker logs "$run_id" >&2
  exit 1
fi
echo "ok: the image reports the version it was built as" >&2
