#!/bin/bash

#
# Probe whether docker services can read systemd credentials on a typesofants host, run from this
# machine:
#
#   scripts/probe-dockerd.sh 001
#
# Docker services get secrets through compose `secrets: file: "{{SECRETS_DIR}}/{name}.secret"`, with
# SECRETS_DIR=./secrets inside the install directory today. The plan is SECRETS_DIR=/run/credentials/%n,
# which only works if dockerd (possibly a confined snap) can read that directory. This starts real
# throwaway units (runtime-only, under /run/systemd/system) running the same docker-compose binary that
# deployed units use:
#
#   bind_mount_run_dir         docker run -v of a root-only file under /run (baseline, no credentials)
#   bind_mount_credential      docker run -v of /run/credentials/%n/probe from a LoadCredential= unit
#   compose_secret_baseline    compose `secrets: file:` from a file in the install-directory style path
#   compose_secret_credential  compose `secrets: file: /run/credentials/%n/probe`, the planned setup
#
# Uses an image already on the host, never pulls. Everything is cleaned up.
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

echo "Host:     $(hostname)"
echo "systemd:  $(systemctl --version | head -n 1)"

docker_bin="$(command -v docker || true)"
if [[ -z "$docker_bin" ]]; then
  echo "No docker binary found, nothing to probe."
  exit 1
fi
echo "docker:   $docker_bin -> $(readlink -f "$docker_bin")"
echo "          $("$docker_bin" version --format 'client {{.Client.Version}}, server {{.Server.Version}}' 2>&1)"
echo "          security options: $("$docker_bin" info --format '{{.SecurityOptions}}' 2>&1)"
echo "          root dir: $("$docker_bin" info --format '{{.DockerRootDir}}' 2>&1)"
if command -v snap > /dev/null && snap list docker > /dev/null 2>&1; then
  echo "          installed as snap: $(snap list docker | tail -n 1)"
fi

# Deployed units call /snap/bin/docker-compose, so prefer it.
if [[ -x /snap/bin/docker-compose ]]; then
  compose=(/snap/bin/docker-compose)
elif command -v docker-compose > /dev/null; then
  compose=("$(command -v docker-compose)")
else
  compose=("$docker_bin" compose)
fi
echo "compose:  ${compose[*]} ($("${compose[@]}" version 2>&1 | head -n 1))"
echo "docker group members (docker access is root-equivalent): $(getent group docker | cut -d: -f4)"
echo

probe_dir="$(mktemp -d /run/probe-dockerd.XXXXXX)"
# Compose projects live under /home/ant/service today. A strictly confined snap can only read
# non-hidden paths under /home, so mirror that rather than using /run or /tmp.
compose_dir="$(mktemp -d /home/ant/probe-dockerd-XXXXXX)"
expected="typesofants-probe-$RANDOM$RANDOM"
printf '%s' "$expected" > "$probe_dir/plain"
printf '%s' "$expected" > "$compose_dir/plain.secret"
chmod 0600 "$probe_dir/plain" "$compose_dir/plain.secret"
grep_bin="$(command -v grep)"

declare -A result
unit_paths=()

function cleanup() {
  for unit_path in "${unit_paths[@]}"; do
    systemctl stop "$(basename "$unit_path")" 2> /dev/null
    systemctl reset-failed "$(basename "$unit_path")" 2> /dev/null
    rm -f "$unit_path"
  done
  systemctl daemon-reload
  for project in "$compose_dir"/*/; do
    [[ -f "$project/docker-compose.yml" ]] && (cd "$project" && "${compose[@]}" down --remove-orphans > /dev/null 2>&1)
  done
  rm -rf "$probe_dir" "$compose_dir"
}
trap cleanup EXIT

# Find a local image that has `cat`, without pulling anything.
image=""
while read -r candidate; do
  [[ "$candidate" == *"<none>"* ]] && continue
  if timeout 60 "$docker_bin" run --rm --network none --entrypoint cat "$candidate" /etc/hostname > /dev/null 2>&1; then
    image="$candidate"
    break
  fi
done < <("$docker_bin" images --format '{{.Repository}}:{{.Tag}}' | head -n 10)

if [[ -z "$image" ]]; then
  echo "No local image with 'cat' found among the first 10 images, cannot probe."
  exit 1
fi
echo "Test image: $image"
echo

# Write a oneshot unit with the given [Service] lines and ExecStart command, which must print the
# expected value on stdout. The unit passes only if it does.
function probe() {
  local name="$1"
  local command="$2"
  shift 2
  local unit="probe-dockerd-${name//_/-}.service"
  local unit_path="/run/systemd/system/$unit"
  unit_paths+=("$unit_path")
  # Unit names repeat across probe runs, so only read journal lines from this run.
  local since
  since="@$(date +%s)"

  {
    echo "[Unit]"
    echo "Description=types-of-ants probe-dockerd $name"
    echo
    echo "[Service]"
    echo "Type=oneshot"
    echo "TimeoutStartSec=120"
    printf '%s\n' "$@"
    echo "ExecStart=/bin/sh -c '$command | $grep_bin -qxF $expected'"
  } > "$unit_path"
  systemctl daemon-reload

  if systemctl start "$unit" 2> /dev/null; then
    echo "PASS  $name"
    result[$name]=pass
  else
    echo "FAIL  $name"
    result[$name]=fail
    journalctl -u "$unit" --since "$since" -o cat --no-pager 2> /dev/null | while read -r line; do echo "        $line"; done
  fi
}

# Write a compose project named $1 whose only secret comes from file $2.
function compose_project() {
  local name="$1"
  local secret_file="$2"
  local dir="$compose_dir/$name"
  mkdir -p "$dir"
  # docker-compose v1 reads a file without "version" as the legacy v1 format, which has no secrets.
  cat > "$dir/docker-compose.yml" << YAML
version: "3.8"

services:
  probe:
    image: "$image"
    entrypoint: ["cat", "/run/secrets/probe"]
    network_mode: none
    secrets:
      - probe

secrets:
  probe:
    file: "$secret_file"
YAML
  echo "$dir"
}

probe bind_mount_run_dir \
  "$docker_bin run --rm --network none --entrypoint cat -v $probe_dir/plain:/run/secrets/probe:ro $image /run/secrets/probe"

probe bind_mount_credential \
  "$docker_bin run --rm --network none --entrypoint cat -v /run/credentials/probe-dockerd-bind-mount-credential.service/probe:/run/secrets/probe:ro $image /run/secrets/probe" \
  "LoadCredential=probe:$probe_dir/plain"

baseline_dir="$(compose_project baseline "$compose_dir/plain.secret")"
probe compose_secret_baseline \
  "cd $baseline_dir && ${compose[*]} run --rm -T probe"

credential_dir="$(compose_project credential /run/credentials/probe-dockerd-compose-secret-credential.service/probe)"
probe compose_secret_credential \
  "cd $credential_dir && ${compose[*]} run --rm -T probe" \
  "LoadCredential=probe:$probe_dir/plain"

echo
echo "Summary for $(hostname):"
if [[ "${result[compose_secret_credential]}" == pass ]]; then
  echo "  Docker services can use SECRETS_DIR=/run/credentials/%n with compose secrets as-is."
elif [[ "${result[bind_mount_credential]}" == pass ]]; then
  echo "  dockerd can read /run/credentials, but compose secrets from it fail, see the journal above."
elif [[ "${result[bind_mount_run_dir]}" == fail ]]; then
  echo "  dockerd cannot bind-mount files from /run at all, likely snap confinement."
else
  echo "  dockerd can read /run, but not /run/credentials/<unit>."
fi
if [[ "${result[compose_secret_baseline]}" != pass ]]; then
  echo "  Compose secrets fail even from the install-directory style path, so the probe setup itself"
  echo "  differs from deployed units, treat the other results with suspicion."
fi
EOF

log "Probing docker credential support on antworker${num} (${remote_host}:${port})..."
ssh -p "$port" -i "$identity" -t "$target" "sudo bash -c $(printf '%q' "$probe")"
