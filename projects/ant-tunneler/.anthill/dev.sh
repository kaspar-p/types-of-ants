#!/bin/bash

# Puts this laptop on the typesofants tailnet, the prod one the hosts are on, as ant-tunneler does a
# host. tailscaled runs under a launchd daemon, not in the foreground: it outlives this script, and
# starts at boot. Run it again after changing tailscaled.plist, and it reinstalls the daemon.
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

rendered="$(mktemp)"
trap 'rm -f "$rendered"' EXIT
sed "s|@TAILSCALED@|$prefix/bin/tailscaled|" "$(dirname "$0")/tailscaled.plist" >"$rendered"

if ! cmp -s "$rendered" "$plist"; then
  echo "installing $plist" >&2
  sudo install -m 644 "$rendered" "$plist"
  sudo launchctl bootout "system/$label" 2>/dev/null || true
  sudo launchctl bootstrap system "$plist"
elif ! launchctl print "system/$label" >/dev/null 2>&1; then
  sudo launchctl bootstrap system "$plist"
fi

backend=""
for _ in $(seq 1 50); do
  backend="$("$tailscale" status --json 2>/dev/null | grep -o '"BackendState": *"[A-Za-z]*"' | grep -o '[A-Za-z]*"$' | tr -d '"')" &&
    [[ -n "$backend" ]] && break
  sleep 0.2
done
[[ -n "$backend" ]] || { echo "ANT-ERR-197: tailscaled never answered, see /var/log/tailscaled.log" >&2; exit 1; }

if [[ "$backend" != Running ]]; then
  key="$TYPESOFANTS_SECRET_DIR/headscale_preauth_key.secret"
  [[ -s "$key" ]] || {
    echo "tailscaled is logged out and there's no key at $key: ah tool tailnet join kasparlaptop" >&2
    exit 1
  }
  sudo "$tailscale" up --login-server="$url" --auth-key="file:$key" --accept-routes
fi
# Nor asks Tailscale for updates: Homebrew updates it.
sudo "$tailscale" set --update-check=false --auto-update=false

"$tailscale" status
