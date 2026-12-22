#!/bin/bash

# api-key.sh: replaces ant-switchboard's REST API key, the one `ah tool tailnet` authenticates
# with, from the host ant-switchboard runs on.
#
# It's the way in that needs no API key: headscale's own CLI, over headscale's unix socket, which
# only root on this host can open. So it works when every API key is lost, expired or leaked.
#
# Run it from the laptop, at the repository's root. The key goes straight into the secret
# `ah tool tailnet` reads:
#
#   ssh antworker007 sudo /home/ant/service/ant-switchboard/current/api-key.sh \
#     > projects/ant-zookeeper/dev-fs/dev-fs/secrets-db/prod/ant_switchboard_api_key.secret
#
# Then `ah tool tailnet list` answers. antworker007 is where services.json runs
# ant-switchboard today; if it moves, ssh to its new host instead.
#
# When to run it:
#   - Once, after ant-switchboard's first deploy: there's no key yet.
#   - When `ah tool tailnet` answers 401: the key was expired, or the secret was lost.
#   - When the key may have leaked and the laptop that holds it is gone, like a stolen laptop.
#     Run it from another machine and keep what it prints there.
# To replace a key that still works, `ah tool tailnet rotate-api-key` does the same through the
# API, with no ssh.
#
# What it does, in order:
#   1. Makes a key that expires in 100 years: it's replaced when it may have leaked, never
#      because it ran out.
#   2. Prints it to stdout, alone, and nothing else there, so the redirect above writes only the
#      key. Everything else goes to stderr.
#   3. Only then expires every other API key, so exactly one works afterwards: this one. If the
#      print fails, like a redirect into a directory that isn't there, nothing is expired.
# Nodes, their keys and their connections are untouched: an API key only manages the tailnet.
#
# It needs no environment of its own, so it works under a bare `sudo`. It finds headscale's
# socket in the environment of the running `headscale serve` from this install, where run.sh
# exported it, and uses the headscale binary and config.yaml next to this script. So
# ant-switchboard has to be running. It runs as root, to read that process's environment and
# open the socket.

set -euo pipefail

if [[ "${1:-}" == "-h" || "${1:-}" == "--help" ]]; then
  sed -n '3,/^$/{s/^# \{0,1\}//;p;}' "$0" >&2
  exit 0
fi

install_dir="$(cd "$(dirname "$0")" && pwd -P)"
headscale_bin="$install_dir/headscale"

socket=""
for proc in /proc/[0-9]*; do
  [[ "$(readlink -f "$proc/exe" 2>/dev/null)" == "$headscale_bin" ]] || continue
  socket="$(tr '\0' '\n' <"$proc/environ" | sed -n 's/^HEADSCALE_UNIX_SOCKET=//p')"
  [[ -n "$socket" ]] && break
done
if [[ -z "$socket" ]]; then
  echo "ANT-ERR-196: no running headscale from $install_dir, is ant-switchboard up? Run as root." >&2
  exit 1
fi

headscale() {
  HEADSCALE_UNIX_SOCKET="$socket" "$headscale_bin" -c "$install_dir/config.yaml" --force "$@" </dev/null
}

key="$(headscale apikeys create --expiration 100y)"
echo "$key"

# Listed as "prefix":"hskey-api-<prefix>-***", the start of the key each names.
expired=0
while read -r prefix; do
  [[ "$key" == "${prefix%\*\*\*}"* ]] && continue
  headscale apikeys expire --prefix "$prefix" >/dev/null
  expired=$((expired + 1))
done < <(headscale apikeys list -o json-line | grep -o '"prefix":"[^"]*"' | cut -d'"' -f4)
echo "made a new API key, and expired the $expired others" >&2
