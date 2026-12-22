#!/bin/bash

# Checks a policy file, $2, with headscale's own policy check, $1 a headscale binary for this
# machine: that it parses, and that its "tests" hold. The tests resolve users and tags to nodes, so a
# throwaway headscale has each user the policy names, a host and a router. `make release` runs it, so a
# broken policy never ships.

set -euo pipefail

# shellcheck source-path=SCRIPTDIR source=throwaway-headscale.sh
source "$(dirname "$0")/throwaway-headscale.sh"
throwaway_headscale "$1" "$2"
policy="$(cd "$(dirname "$2")" && pwd)/$(basename "$2")"

node() {
  local key
  key="hskey-authreq-$(openssl rand -hex 12)"
  headscale debug create-node --name "$1" --user "$2" --key "$key" >/dev/null
  headscale auth register --auth-id "$key" --user "$2" >/dev/null
}
tag() {
  local id
  id="$(headscale nodes list -o json | jq -r --arg n "$1" '.[] | select(.given_name == $n) | .id')"
  headscale nodes tag --identifier "$id" --tags "$2" >/dev/null
}

# Each user the policy names, like kasparlaptop@, with a node of its own.
users="$(jq -r '.. | strings | select(test("^[A-Za-z0-9._-]+@")) | sub("@.*"; "")' "$policy" | sort -u)"
[[ -n "$users" ]] || { echo "$policy names no user" >&2; exit 1; }
for user in $users; do
  headscale users create "$user" >/dev/null
  node "$user" "$user"
done
# Tagged nodes belong to their tags, not a user.
first_user="$(head -n1 <<<"$users")"
node host "$first_user"
node router "$first_user"
tag host tag:host
tag router tag:host,tag:router

headscale policy check --file "$policy"
