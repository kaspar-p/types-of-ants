#!/bin/bash

# `ah dev ant-tunneler` puts the laptop on the tailnet: it installs a launchd daemon running
# Homebrew's tailscaled with logs to Tailscale off, from a config naming headscale, the laptop's key
# from secrets/dev, its routes and no update checks. It reinstalls the daemon when the repository's
# plist or the config changes, leaves it alone when neither has, and starts it again when
# tailscaled is logged out, so it logs in with the key. Fakes of brew, sudo, launchctl and
# tailscale on PATH stand in for the real ones, and the daemon and its config go into scratch
# directories, so the laptop's own are untouched.

set -euo pipefail

tests_dir="$(cd "$(dirname "$0")" && pwd)"
dev_sh="$tests_dir/../.anthill/dev.sh"
repository_root="$(cd "$tests_dir/../../.." && pwd)"
label=org.typesofants.tailscaled

work="$(mktemp -d)"
trap 'rm -rf "$work"' EXIT
mkdir -p "$work/fakes" "$work/prefix/bin" "$work/daemons" "$work/tailscale" "$work/secrets" "$work/state"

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
  bootstrap)
    touch "$work/state/loaded"
    # tailscaled starting logs in with its config's key, when the key file has one.
    key="\$(jq -r '.AuthKey // ""' "$work/tailscale/typesofants.json" | sed 's/^file://')"
    if [[ -s "\$key" ]]; then echo Running >"$work/state/backend"; fi
    ;;
  bootout) rm -f "$work/state/loaded" ;;
esac
FAKE
cat >"$work/prefix/bin/tailscale" <<FAKE
#!/bin/bash
echo "tailscale \$*" >>"$work/calls.log"
case "\$1" in
  status) echo "{\"BackendState\": \"\$(cat "$work/state/backend")\"}" ;;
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
  PATH="$work/fakes:$PATH" LAUNCH_DAEMONS_DIR="$work/daemons" TAILSCALE_DIR="$work/tailscale" \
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
config="$work/tailscale/typesofants.json"
[[ -f "$plist" ]] || fail "no daemon installed"
plutil -lint "$plist" >/dev/null || fail "the installed plist isn't valid"
grep -q "<string>$work/prefix/bin/tailscaled</string>" "$plist" || fail "the daemon doesn't run Homebrew's tailscaled"
grep -q "<string>--no-logs-no-support</string>" "$plist" || fail "the daemon runs tailscaled with logs to Tailscale on"
grep -q "<string>--config=$config</string>" "$plist" || fail "the daemon doesn't run tailscaled from its config"
# launchd's tailscaled reads the key at every start, and macOS keeps a root daemon out of the
# repository under ~/Desktop: the key is a copy in tailscaled's own directory, readable by root alone.
copy="$work/tailscale/headscale_preauth_key.secret"
[[ "$(jq -c '{ServerURL, AuthKey, acceptRoutes, AutoUpdate}' "$config")" == \
  "{\"ServerURL\":\"$url\",\"AuthKey\":\"file:$copy\",\"acceptRoutes\":true,\"AutoUpdate\":{\"Check\":false,\"Apply\":false}}" ]] ||
  fail "the config isn't headscale, the key's copy, its routes and no update checks: $(cat "$config")"
cmp -s "$copy" "$key" || fail "the key's copy isn't the laptop's key"
[[ "$(stat -f %Lp "$copy")" == 600 ]] || fail "the key's copy is mode $(stat -f %Lp "$copy"), not 600"
called "launchctl bootstrap system $plist" || fail "the daemon wasn't loaded"
[[ "$(cat "$work/state/backend")" == Running ]] || fail "tailscaled didn't log in"
echo "ok: a first run installs the daemon and its config, and tailscaled logs in with the laptop's key" >&2

dev || { cat "$work/stderr" >&2; fail "a second run failed"; }
called "launchctl bootstrap" && fail "an unchanged, loaded daemon was loaded again"
called "launchctl bootout" && fail "an unchanged daemon was unloaded"
echo "ok: a second run leaves the daemon alone" >&2

echo '<!-- an older daemon -->' >>"$plist"
dev || { cat "$work/stderr" >&2; fail "a run over a changed daemon failed"; }
called "launchctl bootout system/$label" || fail "a changed daemon wasn't unloaded"
called "launchctl bootstrap system $plist" || fail "a changed daemon wasn't loaded again"
grep -q "an older daemon" "$plist" && fail "a changed daemon wasn't reinstalled"
echo "ok: a changed daemon is reinstalled and reloaded" >&2

echo '{"Version": "alpha0"}' >"$config"
dev || { cat "$work/stderr" >&2; fail "a run over a changed config failed"; }
called "launchctl bootout system/$label" || fail "a changed config didn't unload the daemon"
called "launchctl bootstrap system $plist" || fail "a changed config didn't load the daemon again"
jq -e .acceptRoutes "$config" >/dev/null || fail "a changed config wasn't rewritten"
echo "ok: a changed config is rewritten and the daemon reloaded" >&2

echo NeedsLogin >"$work/state/backend"
dev || { cat "$work/stderr" >&2; fail "a logged-out run with a key failed"; }
called "launchctl bootstrap system $plist" || fail "a logged-out tailscaled wasn't started again to log in"
[[ "$(cat "$work/state/backend")" == Running ]] || fail "a logged-out tailscaled didn't log in"
echo "ok: logged out with a key, tailscaled starts again and logs in" >&2

echo NeedsLogin >"$work/state/backend"
: >"$key"
dev && fail "a logged-out run with no key succeeded"
grep -q "ah tool tailnet join" "$work/stderr" || fail "a logged-out run with no key said: $(cat "$work/stderr")"
echo "ok: logged out with no key, it says how to get one" >&2
