#!/bin/bash

# A throwaway headscale on free local ports, with nothing persisted, for checks and tests. Sourced,
# `throwaway_headscale <headscale binary for this machine> <policy file>` starts it and defines
# `headscale` to run its CLI. Run, it serves until its stdin closes, and first prints its URL and an
# API key for its REST API on one line.

throwaway_headscale() {
  local headscale_bin policy
  headscale_bin="$(cd "$(dirname "$1")" && pwd)/$(basename "$1")"
  policy="$(cd "$(dirname "$2")" && pwd)/$(basename "$2")"

  throwaway_dir="$(mktemp -d)"
  throwaway_pid=""
  trap throwaway_cleanup EXIT

  # headscale refuses to start without a DERP region, this one is never dialed.
  cat >"$throwaway_dir/derp.yaml" <<DERP
regions:
  900:
    regionid: 900
    regioncode: check
    regionname: check
    nodes:
      - name: 900a
        regionid: 900
        hostname: derp.invalid
DERP

  local port
  port="$(free_port)"
  throwaway_url="http://127.0.0.1:$port"
  cat >"$throwaway_dir/config.yaml" <<CONFIG
server_url: $throwaway_url
listen_addr: 127.0.0.1:$port
metrics_listen_addr: 127.0.0.1:$(free_port)
grpc_listen_addr: 127.0.0.1:$(free_port)
disable_check_updates: true
noise: { private_key_path: $throwaway_dir/noise_private.key }
prefixes: { v4: 100.64.0.0/10, v6: fd7a:115c:a1e0::/48 }
derp: { server: { enabled: false }, urls: [], paths: [$throwaway_dir/derp.yaml], auto_update_enabled: false }
database: { type: sqlite, sqlite: { path: $throwaway_dir/db.sqlite } }
policy: { mode: file, path: $policy }
dns: { magic_dns: false, override_local_dns: false }
unix_socket: $throwaway_dir/headscale.sock
CONFIG

  throwaway_bin="$headscale_bin"
  "$headscale_bin" -c "$throwaway_dir/config.yaml" serve >"$throwaway_dir/serve.log" 2>&1 &
  throwaway_pid=$!
  for _ in $(seq 1 100); do
    [[ -S "$throwaway_dir/headscale.sock" ]] && return 0
    if ! kill -0 "$throwaway_pid" 2>/dev/null; then
      cat "$throwaway_dir/serve.log" >&2
      return 1
    fi
    sleep 0.1
  done
  echo "headscale never opened its socket" >&2
  return 1
}

headscale() { "$throwaway_bin" -c "$throwaway_dir/config.yaml" --force "$@" </dev/null; }

throwaway_cleanup() {
  if [[ -n "${throwaway_pid:-}" ]]; then
    kill "$throwaway_pid" 2>/dev/null || true
    wait "$throwaway_pid" 2>/dev/null || true
  fi
  [[ -n "${throwaway_dir:-}" ]] && rm -rf "$throwaway_dir"
}

free_port() { python3 -c 'import socket; s = socket.socket(); s.bind(("127.0.0.1", 0)); print(s.getsockname()[1])'; }

if [[ "${BASH_SOURCE[0]}" == "$0" ]]; then
  set -euo pipefail
  throwaway_headscale "$1" "$2"
  echo "$throwaway_url $(headscale apikeys create --expiration 1h)"
  read -r _ || true
fi
