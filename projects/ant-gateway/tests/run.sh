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

# A request as Cloudflare sends one: its access log line has what tells Cloudflare's time from
# ours, which PoP sent it, whether the connection and TLS session were reused, and the TCP RTT.
curl -sk -o /dev/null --http2 --resolve "www.typesofants.org:${tls_port##*:}:127.0.0.1" \
  -H 'CF-Ray: 8f1234567890abcd-MCI' -H 'CF-IPCountry: US' -H 'CF-Connecting-IP: 203.0.113.7' \
  -H 'CF-Visitor: {"scheme":"https"}' -H 'Accept-Encoding: gzip' -H 'Accept-Language: en' \
  -H 'Cookie: typesofants_auth=secret' -H 'Authorization: Bearer secret' \
  "https://www.typesofants.org:${tls_port##*:}/log-fields?x=1"
sleep 0.5
line="$(docker logs "$run_id" 2>/dev/null | grep '"uri":"/log-fields?x=1"' | tail -n 1)"

# expect_field <jq filter> <description>
expect_field() {
  if ! jq -e "$1" >/dev/null 2>&1 <<<"$line"; then
    echo "FAIL: the access log line doesn't have $2 ($1): $line" >&2
    failed=1
  else
    echo "ok: the access log line has $2" >&2
  fi
}

expect_field '.cf_ray == "8f1234567890abcd-MCI"' "Cloudflare's ray, which ends in its PoP"
expect_field '.cf_pop == "MCI"' "Cloudflare's PoP"
expect_field '.cf_ipcountry == "US"' "the visitor's country, as Cloudflare saw it"
expect_field '.cf_connecting_ip == "203.0.113.7"' "the visitor's address, as Cloudflare saw it"
expect_field '.cf_visitor == "{\"scheme\":\"https\"}"' "the scheme the visitor used with Cloudflare"
expect_field '.request_id | test("^[0-9a-f]{32}$")' "a request id"
expect_field '.msec | type == "number"' "the time in milliseconds"
expect_field '.scheme == "https"' "the scheme"
expect_field '.server_port == 443' "the port"
expect_field '.remote_port | type == "number"' "the client's port"
expect_field '.connection | type == "number"' "the connection's serial number"
expect_field '.connection_requests == 1' "the request's number on its connection"
expect_field '.tcpinfo_rtt | type == "number"' "the TCP round trip to the client"
expect_field '.tcpinfo_rttvar | type == "number"' "the TCP round trip's variance"
expect_field '.ssl_protocol == "TLSv1.3"' "the TLS version"
expect_field '.ssl_cipher | length > 0' "the TLS cipher"
expect_field '.ssl_curve | length > 0' "the TLS key exchange"
expect_field '.ssl_session_reused == "."' "whether the TLS session was resumed"
expect_field '.ssl_server_name == "www.typesofants.org"' "the TLS server name"
expect_field '.bytes_sent | type == "number"' "the bytes sent, headers included"
expect_field '.request_completion == "OK"' "whether the response was sent whole"
expect_field 'has("upstream_addr") and has("upstream_status")' "the upstream that answered"
expect_field 'has("upstream_connect_time") and has("upstream_header_time")' "the upstream's connect and header times"
expect_field 'has("upstream_response_length")' "the upstream's response size"
expect_field 'has("content_type") and has("location")' "the response's type and redirect"
expect_field '.accept_encoding == "gzip" and .accept_language == "en"' "what the client accepts"
expect_field '(tostring | test("secret")) | not' "no cookie or Authorization header"

if [ "$failed" != 0 ]; then
  docker logs "$run_id" >&2
  exit 1
fi
