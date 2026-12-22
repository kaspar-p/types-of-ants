#!/bin/bash

# Builds ant-gateway's image and runs it with a throwaway certificate and no routes, then asks it
# what a visitor would: plain HTTP sent to port 443, like http://beta.typesofants.org:443, is sent
# on to HTTPS instead of nginx's 400.

set -euo pipefail

tests_dir="$(cd "$(dirname "$0")" && pwd)"
project_root="$(cd "$tests_dir/.." && pwd)"

run_id="ant-gateway-test-$$"
work="$(mktemp -d)"
cleanup() {
  docker rm -f "$run_id" >/dev/null 2>&1 || true
  docker rmi "$run_id" >/dev/null 2>&1 || true
  rm -rf "$work"
}
trap cleanup EXIT

docker build --quiet --tag "$run_id" "$project_root" >/dev/null

mkdir -p "$work/secrets" "$work/routes.d"
openssl req -x509 -newkey rsa:2048 -nodes -days 1 -subj "/CN=typesofants.org" \
  -keyout "$work/secrets/tls_key" -out "$work/secrets/tls_cert" 2>/dev/null
# nginx's workers read the key as the nginx user.
chmod 644 "$work/secrets/tls_key"

docker run --detach --name "$run_id" --publish 127.0.0.1::443 \
  --env ANT_GATEWAY_FQDN=typesofants.org \
  --volume "$work/secrets:/run/secrets:ro" \
  --volume "$work/routes.d:/etc/nginx/routes.d:ro" \
  "$run_id" >/dev/null
tls_port="$(docker port "$run_id" 443/tcp)"

for _ in $(seq 1 50); do
  curl -sk -o /dev/null "https://$tls_port/" && break
  sleep 0.2
done

failed=0

# expect_redirect <host> <url> <location>
expect_redirect() {
  local response
  response="$(curl -s -o /dev/null -w '%{http_code} %{redirect_url}' -H "Host: $1" "$2")"
  if [ "$response" != "308 $3" ]; then
    echo "FAIL: $2 as $1 answered [$response], not [308 $3]" >&2
    failed=1
  else
    echo "ok: $2 as $1 is sent on to $3" >&2
  fi
}

expect_redirect beta.typesofants.org "http://$tls_port/ants?x=1" "https://beta.typesofants.org/ants?x=1"
expect_redirect www.typesofants.org "http://$tls_port/" "https://www.typesofants.org/"

if [ "$failed" != 0 ]; then
  docker logs "$run_id" >&2
  exit 1
fi
