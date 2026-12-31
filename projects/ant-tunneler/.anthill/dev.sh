#!/bin/bash

# Puts this laptop on the typesofants tailnet, the prod one the hosts are on, as ant-tunneler does a
# host. tailscaled runs under a launchd daemon, not in the foreground: it outlives this script, and
# starts at boot, from a config like a host's. Run it again after changing tailscaled.plist or the
# config, and it reinstalls both.
#
# Usage: `ah tool tailnet join kasparlaptop`, which writes the laptop's single-use key, then
# `ah dev ant-tunneler`. Once logged in, tailscaled's state logs it in, so the key is only for the
# first login. Stop it with `sudo launchctl bootout system/org.typesofants.tailscaled`.

set -euo pipefail

repository_root="$(git rev-parse --show-toplevel)"
label=org.typesofants.tailscaled
plist="${LAUNCH_DAEMONS_DIR:-/Library/LaunchDaemons}/$label.plist"

[[ "$(uname -s)" == Darwin ]] || { echo "ah dev ant-tunneler runs on the laptop, a Mac" >&2; exit 1; }
prefix="$(brew --prefix tailscale 2>/dev/null)" && [[ -x "$prefix/bin/tailscaled" ]] ||
  { echo "no tailscaled: brew install tailscale" >&2; exit 1; }
tailscale="$prefix/bin/tailscale"

# The prod tailnet's coordination server, as the hosts log in to it.
url="$(sed -n 's/^ANT_SWITCHBOARD_URL="\(.*\)"$/\1/p' \
  "$repository_root/projects/ant-zookeeper/dev-fs/dev-fs/envs/prod.build.cfg")"
[[ -n "$url" ]] || { echo "no ANT_SWITCHBOARD_URL in prod.build.cfg" >&2; exit 1; }

key="$TYPESOFANTS_SECRET_DIR/headscale_preauth_key.secret"
tailscale_dir="${TAILSCALE_DIR:-/Library/Tailscale}"
config="$tailscale_dir/typesofants.json"
# tailscaled reads the key at every start, and macOS keeps a root daemon out of the repository
# under ~/Desktop: it reads a copy in its own directory, readable by root alone. Without a key the
# config names none, as a missing file stops tailscaled.
copy="$tailscale_dir/headscale_preauth_key.secret"
auth_key=""
if [[ -s "$key" ]]; then
  auth_key="\"AuthKey\": \"file:$copy\","
fi

rendered="$(mktemp -d)"
trap 'rm -rf "$rendered"' EXIT
sed -e "s|@TAILSCALED@|$prefix/bin/tailscaled|" -e "s|@CONFIG@|$config|" \
  "$(dirname "$0")/tailscaled.plist" >"$rendered/plist"
# Every setting, read by tailscaled as it starts, as a host's: the key logs it in when it's logged
# out, it takes the hosts' LAN routes, and Homebrew updates it, not Tailscale.
cat >"$rendered/config" <<CONFIG
{
  "Version": "alpha0",
  "ServerURL": "$url",
  $auth_key
  "acceptRoutes": true,
  "AutoUpdate": {"Check": false, "Apply": false}
}
CONFIG

load() { sudo launchctl bootstrap system "$plist"; }
unload() { sudo launchctl bootout "system/$label" 2>/dev/null || true; }

if ! cmp -s "$rendered/plist" "$plist" || ! cmp -s "$rendered/config" "$config" ||
  { [[ -s "$key" ]] && ! sudo cmp -s "$key" "$copy"; }; then
  echo "installing $plist and $config" >&2
  sudo install -d "$tailscale_dir"
  if [[ -s "$key" ]]; then
    sudo install -m 600 "$key" "$copy"
  fi
  sudo install -m 644 "$rendered/config" "$config"
  sudo install -m 644 "$rendered/plist" "$plist"
  unload
  load
elif ! launchctl print "system/$label" >/dev/null 2>&1; then
  load
fi

backend() {
  "$tailscale" status --json 2>/dev/null | grep -o '"BackendState": *"[A-Za-z]*"' | grep -o '[A-Za-z]*"$' | tr -d '"'
}
# Waits for tailscaled to answer, until it's in the state $1 when given.
wait_backend() {
  local state=""
  for _ in $(seq 1 50); do
    state="$(backend)" && [[ -n "$state" && (-z "${1:-}" || "$state" == "$1") ]] && break
    sleep 0.2
  done
  echo "$state"
}

state="$(wait_backend)"
[[ -n "$state" ]] || { echo "ANT-ERR-197: tailscaled never answered, see /var/log/tailscaled.log" >&2; exit 1; }

# tailscaled reads the key only as it starts: logged out, it starts again to log in with it.
if [[ "$state" != Running ]]; then
  [[ -s "$key" ]] || {
    echo "tailscaled is logged out and there's no key at $key: ah tool tailnet join kasparlaptop" >&2
    exit 1
  }
  unload
  load
  [[ "$(wait_backend Running)" == Running ]] ||
    { echo "tailscaled didn't log in with $key, see /var/log/tailscaled.log" >&2; exit 1; }
fi

"$tailscale" status
