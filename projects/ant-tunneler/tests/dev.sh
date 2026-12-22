#!/bin/bash

# `ah dev ant-tunneler` puts the laptop on the tailnet: it installs a launchd daemon running
# Homebrew's tailscaled with logs to Tailscale off, reinstalls it when the repository's plist
# changes, leaves it alone when it hasn't, and logs in with the laptop's key from secrets/dev when
# tailscaled is logged out. Fakes of brew, sudo, launchctl and tailscale on PATH stand in for the
# real ones, and the daemon goes into a scratch directory, so the laptop's own is untouched.

set -euo pipefail

tests_dir="$(cd "$(dirname "$0")" && pwd)"
dev_sh="$tests_dir/../.anthill/dev.sh"
repository_root="$(cd "$tests_dir/../../.." && pwd)"
label=org.typesofants.tailscaled

work="$(mktemp -d)"
trap 'rm -rf "$work"' EXIT
mkdir -p "$work/fakes" "$work/prefix/bin" "$work/daemons" "$work/secrets" "$work/state"

# Every fake appends what it was asked to calls.log.
cat >"$work/fakes/brew" <<FAKE
#!/bin/bash
[[ "\$*" == "--prefix tailscale" ]] && echo "$work/prefix"
FAKE
cat >"$work/fakes/sudo" <<FAKE
#!/bin/bash
echo "sudo \$*" >>"$work/calls.log"
exec "\$@"
FAKE
cat >"$work/fakes/launchctl" <<FAKE
#!/bin/bash
echo "launchctl \$*" >>"$work/calls.log"
case "\$1" in
  print) [[ -f "$work/state/loaded" ]] ;;
  bootstrap) touch "$work/state/loaded" ;;
  bootout) rm -f "$work/state/loaded" ;;
esac
FAKE
cat >"$work/prefix/bin/tailscale" <<FAKE
#!/bin/bash
echo "tailscale \$*" >>"$work/calls.log"
case "\$1" in
  status) echo "{\"BackendState\": \"\$(cat "$work/state/backend")\"}" ;;
  up) echo Running >"$work/state/backend" ;;
esac
FAKE
cat >"$work/prefix/bin/tailscaled" <<'FAKE'
#!/bin/bash
FAKE
chmod +x "$work/fakes"/* "$work/prefix/bin"/*

fail() {
  echo "FAIL: $*" >&2
  exit 1
}

# dev.sh's environment, as `ah dev` gives it.
dev() {
  : >"$work/calls.log"
  PATH="$work/fakes:$PATH" LAUNCH_DAEMONS_DIR="$work/daemons" \
    TYPESOFANTS_SECRET_DIR="$work/secrets" PERSIST_DIR="$work/persist" "$dev_sh" >/dev/null 2>"$work/stderr"
}
called() { grep -q -- "$1" "$work/calls.log"; }

url="$(sed -n 's/^ANT_SWITCHBOARD_URL="\(.*\)"$/\1/p' \
  "$repository_root/projects/ant-zookeeper/dev-fs/dev-fs/envs/prod.build.cfg")"
key="$work/secrets/headscale_preauth_key.secret"
printf 'hskey-auth-laptop' >"$key"
echo NeedsLogin >"$work/state/backend"

dev || { cat "$work/stderr" >&2; fail "a first run failed"; }
plist="$work/daemons/$label.plist"
[[ -f "$plist" ]] || fail "no daemon installed"
plutil -lint "$plist" >/dev/null || fail "the installed plist isn't valid"
grep -q "<string>$work/prefix/bin/tailscaled</string>" "$plist" || fail "the daemon doesn't run Homebrew's tailscaled"
grep -q "<string>--no-logs-no-support</string>" "$plist" || fail "the daemon runs tailscaled with logs to Tailscale on"
called "launchctl bootstrap system $plist" || fail "the daemon wasn't loaded"
called "tailscale up --login-server=$url --auth-key=file:$key --accept-routes" ||
  fail "it didn't log in to headscale with the laptop's key: $(cat "$work/calls.log")"
called "tailscale set --update-check=false --auto-update=false" || fail "update checks weren't turned off"
echo "ok: a first run installs and loads the daemon, and logs in with the laptop's key" >&2

dev || { cat "$work/stderr" >&2; fail "a second run failed"; }
called "launchctl bootstrap" && fail "an unchanged, loaded daemon was loaded again"
called "launchctl bootout" && fail "an unchanged daemon was unloaded"
called "tailscale up" && fail "a logged-in tailscaled logged in again"
echo "ok: a second run leaves the daemon and the login alone" >&2

echo '<!-- an older daemon -->' >>"$plist"
dev || { cat "$work/stderr" >&2; fail "a run over a changed daemon failed"; }
called "launchctl bootout system/$label" || fail "a changed daemon wasn't unloaded"
called "launchctl bootstrap system $plist" || fail "a changed daemon wasn't loaded again"
grep -q "an older daemon" "$plist" && fail "a changed daemon wasn't reinstalled"
echo "ok: a changed daemon is reinstalled and reloaded" >&2

echo NeedsLogin >"$work/state/backend"
: >"$key"
dev && fail "a logged-out run with no key succeeded"
grep -q "ah tool tailnet join" "$work/stderr" || fail "a logged-out run with no key said: $(cat "$work/stderr")"
echo "ok: logged out with no key, it says how to get one" >&2
