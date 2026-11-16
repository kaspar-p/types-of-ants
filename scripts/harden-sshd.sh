#!/bin/bash

#
# Harden sshd on a typesofants host, run from this machine:
#
#   scripts/harden-sshd.sh 001
#
# 1. Holds a session open to the host, so a bad config can be rolled back without a lockout.
# 2. Installs /etc/ssh/sshd_config.d/00-typesofants.conf, validates with `sshd -t`, reloads sshd.
# 3. Checks the effective config (`sshd -T`) against the baseline, lists authorized keys.
# 4. Proves a fresh SSH session still logs in, otherwise rolls back through the held session.
#
# Prompts for the ant user's sudo password once (twice if it has to roll back).
#

set -euo pipefail

repository_root="$(git rev-parse --show-toplevel)"

# shellcheck disable=SC1091
source "$repository_root/scripts/lib.sh"

if [[ $# -ne 1 ]]; then
  echo "USAGE: $0 <host-or-num>
    host-or-num: 001, antworker001, antworker001.hosts.typesofants.org
" >> /dev/stderr
  exit 1
fi

num="$("$repository_root/bin/antnum" "$1")"
remote_host="$(dig +short ip.typesofants.org)"
port="13${num}"
target="ant@${remote_host}"
identity="$HOME/.ssh/id_typesofants_ed25519"

control_dir="$(mktemp -d)"
control_socket="$control_dir/ctl"

trap 'ssh -S "$control_socket" -O exit "$target" 2> /dev/null || true; rm -rf "$control_dir"' EXIT

# Run a command as root over the held-open session.
function sudo_on_host() {
  local script="$1"
  ssh -p "$port" -i "$identity" -S "$control_socket" -t "$target" "sudo bash -c $(printf '%q' "$script")"
}

# Runs as root on the host. Exit 1: not applied. Exit 2: applied, but a check failed.
IFS= read -r -d '' apply_and_check << 'EOF' || true
set -euo pipefail

dropin_dir=/etc/ssh/sshd_config.d
dropin="$dropin_dir/00-typesofants.conf"

# Older OpenSSH (Debian buster and earlier) doesn't include sshd_config.d, so a drop-in would be ignored.
if ! grep -qE '^\s*Include\s+/etc/ssh/sshd_config\.d/' /etc/ssh/sshd_config; then
  echo "/etc/ssh/sshd_config does not Include $dropin_dir/*.conf, not applying." >&2
  exit 1
fi

mkdir -p "$dropin_dir"
cat > "$dropin" << 'CONF'
# Managed by types-of-ants scripts/harden-sshd.sh
PasswordAuthentication no
PermitRootLogin no
AllowUsers ant
CONF
chmod 0644 "$dropin"

if ! sshd -t; then
  rm -f "$dropin"
  echo "sshd -t failed, removed $dropin, sshd not reloaded." >&2
  exit 1
fi
systemctl reload ssh 2> /dev/null || systemctl reload sshd

# sshd -T prints the effective config from the files on disk, as lowercase "key value" lines.
config="$(sshd -T)"
failures=0

function setting() {
  local key="$1"
  grep -i "^${key} " <<< "$config" | cut -d' ' -f2- | tr '[:upper:]' '[:lower:]' || true
}

function expect() {
  local key="$1"
  local want="$2"
  local got
  got="$(setting "$key" | tr '\n' ' ' | xargs)"

  if [[ "$got" == "$want" ]]; then
    echo "PASS  $key = $got"
  else
    echo "FAIL  $key = ${got:-<unset>} (want: $want)"
    failures=$((failures + 1))
  fi
}

expect passwordauthentication no
expect permitrootlogin no
expect permitemptypasswords no
expect pubkeyauthentication yes
# OpenSSH >= 8.7 renamed ChallengeResponseAuthentication to KbdInteractiveAuthentication.
if [[ -n "$(setting kbdinteractiveauthentication)" ]]; then
  expect kbdinteractiveauthentication no
else
  expect challengeresponseauthentication no
fi
# AllowUsers may appear once per user, so expect() joins all of them.
expect allowusers ant

echo
echo "Listening on: $(setting port | tr '\n' ' ')"

echo
echo "Keys authorized to log in as ant:"
authorized_keys="$(getent passwd ant | cut -d: -f6)/.ssh/authorized_keys"
if [[ -f "$authorized_keys" ]]; then
  ssh-keygen -lf "$authorized_keys" | sed 's/^/  /'
else
  echo "  <none at $authorized_keys>"
fi

echo
if [[ "$failures" -gt 0 ]]; then
  echo "$failures check(s) failed on $(hostname)."
  exit 2
fi
echo "All checks passed on $(hostname)."
EOF

IFS= read -r -d '' rollback << 'EOF' || true
set -euo pipefail
rm -f /etc/ssh/sshd_config.d/00-typesofants.conf
systemctl reload ssh 2> /dev/null || systemctl reload sshd
EOF

log "Opening held-open session to antworker${num} (${remote_host}:${port})..."
ssh -p "$port" -i "$identity" -M -S "$control_socket" -fN "$target"

log "Applying and checking sshd config on antworker${num}..."
status=0
sudo_on_host "$apply_and_check" || status=$?

if [[ "$status" -eq 1 ]]; then
  log "Not applied on antworker${num}, sshd config is unchanged."
  exit 1
fi

log "Verifying a fresh session can still log in..."
if ! ssh -p "$port" -i "$identity" -o ControlPath=none -o ConnectTimeout=10 "$target" true; then
  log "Fresh session FAILED, rolling back through the held-open session..."
  sudo_on_host "$rollback"
  log "Rolled back antworker${num}, sshd config is back to before."
  exit 1
fi

log "Fresh session OK on antworker${num}."
exit "$status"
