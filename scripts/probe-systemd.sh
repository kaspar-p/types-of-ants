#!/bin/bash

#
# Probe which systemd credential features actually work on a typesofants host, run from this machine:
#
#   scripts/probe-systemd.sh 001
#
# Rather than trusting version numbers, this starts real throwaway units (runtime-only, under
# /run/systemd/system) that try to read a credential, the same way ant-host-agent units would:
#
#   load_credential                          LoadCredential=
#   load_credential_dynamic_user             LoadCredential= with DynamicUser=yes
#   specifier_d                              Environment=TYPESOFANTS_SECRET_DIR=%d
#   load_credential_encrypted                LoadCredentialEncrypted= with a `systemd-creds encrypt` file
#   load_credential_encrypted_dynamic_user   the same, with DynamicUser=yes
#   load_credential_encrypted_plaintext      LoadCredentialEncrypted= pointing at a plaintext file, which
#                                            is what the 2025 attempt (commit 0ee6f7c) did
#
# Side effect: `systemd-creds encrypt --with-key=host` creates /var/lib/systemd/credential.secret if it
# doesn't exist yet. That host key is what encrypted credentials would use anyway. Everything else is
# cleaned up.
#
# Prompts for the ant user's sudo password once.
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

# Runs as root on the host.
IFS= read -r -d '' probe << 'EOF' || true
set -uo pipefail

version_line="$(systemctl --version | head -n 1)"
# shellcheck disable=SC1091
. /etc/os-release

echo "Host:     $(hostname)"
echo "OS:       ${PRETTY_NAME:-unknown}"
echo "Kernel:   $(uname -r) ($(uname -m))"
echo "systemd:  $version_line"
echo

probe_dir="$(mktemp -d /run/probe-systemd.XXXXXX)"
expected="typesofants-probe-$RANDOM$RANDOM"
printf '%s' "$expected" > "$probe_dir/plain"
grep_bin="$(command -v grep)"

declare -A result
unit_paths=()

function cleanup() {
  for unit_path in "${unit_paths[@]}"; do
    systemctl reset-failed "$(basename "$unit_path")" 2> /dev/null
    rm -f "$unit_path"
  done
  systemctl daemon-reload
  rm -rf "$probe_dir"
}
trap cleanup EXIT

# Write a oneshot unit with the given [Service] lines that exits 0 only if it can read the
# credential "probe" from $TYPESOFANTS_SECRET_DIR with the expected content.
function probe() {
  local name="$1"
  shift
  local unit="probe-systemd-${name//_/-}.service"
  local unit_path="/run/systemd/system/$unit"
  unit_paths+=("$unit_path")
  # Unit names repeat across probe runs, so only read journal lines from this run.
  local since
  since="@$(date +%s)"

  {
    echo "[Unit]"
    echo "Description=types-of-ants probe-systemd $name"
    echo
    echo "[Service]"
    echo "Type=oneshot"
    printf '%s\n' "$@"
    echo "ExecStart=$grep_bin -qxF $expected \${TYPESOFANTS_SECRET_DIR}/probe"
  } > "$unit_path"
  systemctl daemon-reload

  if systemctl start "$unit" 2> /dev/null; then
    echo "PASS  $name"
    result[$name]=pass
  else
    local journal
    journal="$(journalctl -u "$unit" --since "$since" -o cat --no-pager 2> /dev/null)"

    # systemd ignores settings and specifiers it doesn't know about, which is different from
    # knowing the feature and failing at it.
    if grep -qE "Unknown key name|Failed to resolve specifiers" <<< "$journal"; then
      echo "UNSUPPORTED  $name"
      result[$name]=unsupported
    else
      echo "FAIL  $name"
      result[$name]=fail
    fi
    while read -r line; do echo "        $line"; done <<< "$journal"
  fi
}

# %n is the full unit name, a specifier every systemd version has, so these isolate the feature being
# tested from %d support.
probe load_credential \
  "LoadCredential=probe:$probe_dir/plain" \
  "Environment=TYPESOFANTS_SECRET_DIR=/run/credentials/%n"

probe load_credential_dynamic_user \
  "LoadCredential=probe:$probe_dir/plain" \
  "Environment=TYPESOFANTS_SECRET_DIR=/run/credentials/%n" \
  "DynamicUser=yes"

probe specifier_d \
  "LoadCredential=probe:$probe_dir/plain" \
  "Environment=TYPESOFANTS_SECRET_DIR=%d"

probe load_credential_encrypted_plaintext \
  "LoadCredentialEncrypted=probe:$probe_dir/plain" \
  "Environment=TYPESOFANTS_SECRET_DIR=/run/credentials/%n"

echo
host_key=/var/lib/systemd/credential.secret
if [[ -f "$host_key" ]]; then
  host_key_state="already existed"
else
  host_key_state="did not exist"
fi

if ! command -v systemd-creds > /dev/null; then
  echo "SKIP  load_credential_encrypted (no systemd-creds binary)"
  echo "SKIP  load_credential_encrypted_dynamic_user (no systemd-creds binary)"
  result[load_credential_encrypted]=fail
  result[load_credential_encrypted_dynamic_user]=fail
else
  echo "TPM2:     $(systemd-creds has-tpm2 2>&1 | tr '\n' ' ')"

  if encrypt_out="$(systemd-creds encrypt --name=probe --with-key=host "$probe_dir/plain" "$probe_dir/probe.cred" 2>&1)"; then
    echo "Host key: $host_key $host_key_state before this probe"
    echo
    probe load_credential_encrypted \
      "LoadCredentialEncrypted=probe:$probe_dir/probe.cred" \
      "Environment=TYPESOFANTS_SECRET_DIR=/run/credentials/%n"

    probe load_credential_encrypted_dynamic_user \
      "LoadCredentialEncrypted=probe:$probe_dir/probe.cred" \
      "Environment=TYPESOFANTS_SECRET_DIR=/run/credentials/%n" \
      "DynamicUser=yes"
  else
    echo "SKIP  load_credential_encrypted (systemd-creds encrypt --with-key=host failed)"
    echo "SKIP  load_credential_encrypted_dynamic_user (systemd-creds encrypt --with-key=host failed)"
    while read -r line; do echo "        $line"; done <<< "$encrypt_out"
    result[load_credential_encrypted]=fail
    result[load_credential_encrypted_dynamic_user]=fail
  fi
fi

echo
echo "Summary for $(hostname):"
if [[ "${result[load_credential_encrypted_dynamic_user]}" == pass ]]; then
  echo "  Encrypted credentials work, including with DynamicUser=yes."
elif [[ "${result[load_credential_encrypted]}" == pass ]]; then
  echo "  Encrypted credentials work, but not with DynamicUser=yes, use a static User= instead."
elif [[ "${result[load_credential]}" == pass ]]; then
  echo "  Only plaintext LoadCredential= works: secrets can leave the tarball and live on tmpfs at"
  echo "  runtime, but are not encrypted at rest."
else
  echo "  No systemd credential support, keep TYPESOFANTS_SECRET_DIR pointing at plain files."
fi

if [[ "${result[specifier_d]}" != pass ]]; then
  echo "  %d does not work, use TYPESOFANTS_SECRET_DIR=/run/credentials/%n instead."
fi

case "${result[load_credential_encrypted_plaintext]}" in
  unsupported)
    echo "  LoadCredentialEncrypted= is an unknown setting on this systemd, units silently ignore it."
    ;;
  fail)
    echo "  LoadCredentialEncrypted= rejects plaintext files, secrets must be encrypted with systemd-creds."
    ;;
  pass)
    echo "  LoadCredentialEncrypted= accepts plaintext files here."
    ;;
esac

# The 2025 attempt (commit 0ee6f7c) used both LoadCredentialEncrypted= and TYPESOFANTS_SECRET_DIR=%d.
if [[ "${result[load_credential_encrypted_plaintext]}" == unsupported && "${result[specifier_d]}" == unsupported ]]; then
  echo "  The 2025 units would fail here: their credentials are ignored and %d doesn't resolve, so"
  echo "  TYPESOFANTS_SECRET_DIR is unset and load_secret() panics."
fi
EOF

log "Probing systemd credential support on antworker${num} (${remote_host}:${port})..."
ssh -p "$port" -i "$identity" -t "$target" "sudo bash -c $(printf '%q' "$probe")"
