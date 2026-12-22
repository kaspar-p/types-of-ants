#!/bin/bash
#
# What a typesofants host is, run as root on it by `ah system probe`. Prints one fact per line,
# `key<TAB>value`: a dot nests a key, a key ending in [] appends to a list. Progress goes to stderr.
#
# A feature tried is `<key>.result`, one of pass, fail, unsupported (the host doesn't know the
# feature at all, unlike failing at it) or skipped, and `<key>.detail` saying why.
#
# Changes nothing that outlives it, except `systemd-creds encrypt --with-key=host` makes
# /var/lib/systemd/credential.secret if there isn't one, the host key encrypted credentials would
# use anyway. Every throwaway unit, directory and compose project is removed on exit.
#

set -uo pipefail

function emit() {
  local key="$1"
  local value="${2:-}"
  value="${value//$'\t'/ }"
  value="${value//$'\n'/ | }"
  printf '%s\t%s\n' "$key" "$value"
}

function emit_lines() {
  local key="$1"
  local line
  while IFS= read -r line; do
    [[ -n "$line" ]] && emit "${key}[]" "$line"
  done
}

function feature() {
  local key="$1"
  local result="$2"
  local detail="${3:-}"
  emit "$key.result" "$result"
  [[ -n "$detail" ]] && emit "$key.detail" "$detail"
}

function progress() {
  echo "[$(hostname)] $*" >&2
}

function boolean() {
  if "$@"; then echo true; else echo false; fi
}

units=()
cleanup_dirs=()
compose_projects=()

function cleanup() {
  local unit dir project
  for unit in "${units[@]}"; do
    systemctl stop "$unit" 2> /dev/null
    systemctl reset-failed "$unit" 2> /dev/null
    rm -f "/run/systemd/system/$unit"
  done
  [[ ${#units[@]} -gt 0 ]] && systemctl daemon-reload
  for project in "${compose_projects[@]}"; do
    (cd "$project" && "${compose[@]}" down --remove-orphans > /dev/null 2>&1)
  done
  for dir in "${cleanup_dirs[@]}"; do
    rm -rf "$dir"
  done
}
trap cleanup EXIT

# Runs a throwaway oneshot unit with the given [Service] lines and records whether it started:
# unit_probe <key> <name> <exec-start> [service-line...]
function unit_probe() {
  local key="$1"
  local name="$2"
  local exec_start="$3"
  shift 3
  if [[ ! -d /run/systemd/system ]]; then
    feature "$key" skipped "systemd isn't running as init"
    return
  fi
  local unit="probe-host-${name//_/-}.service"
  units+=("$unit")
  # Unit names repeat across runs, so only this run's journal lines are read.
  local since
  since="@$(date +%s)"
  {
    echo "[Unit]"
    echo "Description=types-of-ants probe-host $name"
    echo
    echo "[Service]"
    echo "Type=oneshot"
    echo "TimeoutStartSec=120"
    printf '%s\n' "$@"
    echo "ExecStart=$exec_start"
  } > "/run/systemd/system/$unit"
  systemctl daemon-reload

  if systemctl start "$unit" 2> /dev/null; then
    feature "$key" pass
    return
  fi
  local journal
  journal="$(journalctl -u "$unit" --since "$since" -o cat --no-pager 2> /dev/null)"
  # systemd ignores settings and specifiers it doesn't know, which is different from knowing the
  # feature and failing at it.
  local unknown
  unknown="$(grep -E "Unknown key name|Failed to resolve specifiers" <<< "$journal" | head -n 1)"
  if [[ -n "$unknown" ]]; then
    feature "$key" unsupported "$unknown"
  else
    feature "$key" fail "$(tail -n 5 <<< "$journal")"
  fi
}

function probe_meta() {
  emit schema_version 1
  emit host "$(hostname)"
  emit observed_at "$(date -u +%F)"
}

function probe_hardware() {
  progress hardware
  emit hardware.machine "$(uname -m)"
  if [[ -r /proc/device-tree/model ]]; then
    emit hardware.model "$(tr -d '\0' < /proc/device-tree/model)"
    tr '\0' '\n' < /proc/device-tree/compatible | emit_lines hardware.compatible
  fi
  local key value
  for key in sys_vendor product_name board_vendor board_name; do
    value="$(cat "/sys/class/dmi/id/$key" 2> /dev/null)"
    [[ -n "$value" ]] && emit "hardware.dmi.$key" "$value"
  done

  emit hardware.cpu.count "$(nproc --all)"
  awk -F': *' '/^model name/ { print $2 }' /proc/cpuinfo | sort -u | emit_lines hardware.cpu.models
  awk -F': *' '/^CPU implementer/ { print $2 }' /proc/cpuinfo | sort -u | emit_lines hardware.cpu.implementers
  awk -F': *' '/^CPU part/ { print $2 }' /proc/cpuinfo | sort -u | emit_lines hardware.cpu.parts
  cat /sys/devices/system/cpu/cpu*/cpufreq/cpuinfo_max_freq 2> /dev/null |
    awk '{ print int($1 / 1000) }' | sort -un | emit_lines hardware.cpu.max_mhz
  emit hardware.memory_mib "$(awk '/^MemTotal:/ { print int($2 / 1024) }' /proc/meminfo)"
  emit hardware.swap_mib "$(awk '/^SwapTotal:/ { print int($2 / 1024) }' /proc/meminfo)"

  # Loop devices are snaps' squashfs images, which come and go with their revisions. Empty ones, like
  # unused nbd devices, say nothing about the host. lsblk escapes unsafe characters as \xNN, so its
  # pairs are safe to eval.
  local line NAME TYPE SIZE ROTA TRAN MODEL RM FSTYPE MOUNTPOINT
  while IFS= read -r line; do
    eval "$line"
    [[ "$TYPE" == loop || "$SIZE" == 0 ]] && continue
    emit "hardware.block_devices.$NAME.type" "$TYPE"
    emit "hardware.block_devices.$NAME.size_bytes" "$SIZE"
    emit "hardware.block_devices.$NAME.rotational" "$([[ "$ROTA" == 1 ]] && echo true || echo false)"
    emit "hardware.block_devices.$NAME.removable" "$([[ "$RM" == 1 ]] && echo true || echo false)"
    [[ -n "$TRAN" ]] && emit "hardware.block_devices.$NAME.transport" "$TRAN"
    [[ -n "$MODEL" ]] && emit "hardware.block_devices.$NAME.model" "$MODEL"
    [[ -n "$FSTYPE" ]] && emit "hardware.block_devices.$NAME.fstype" "$FSTYPE"
    [[ -n "$MOUNTPOINT" ]] && emit "hardware.block_devices.$NAME.mountpoint" "$MOUNTPOINT"
  done < <(lsblk -b -n -P -o NAME,TYPE,SIZE,ROTA,TRAN,MODEL,RM,FSTYPE,MOUNTPOINT 2> /dev/null)

  emit hardware.root_filesystem.source "$(findmnt -n -o SOURCE /)"
  emit hardware.root_filesystem.fstype "$(findmnt -n -o FSTYPE /)"
  emit hardware.root_filesystem.options "$(findmnt -n -o OPTIONS /)"

  local tpm count=0
  for tpm in /sys/class/tpm/*; do
    [[ -e "$tpm" ]] || continue
    count=$((count + 1))
    emit "hardware.tpm.devices.$(basename "$tpm").version_major" "$(cat "$tpm/tpm_version_major" 2> /dev/null)"
  done
  emit hardware.tpm.count "$count"

  # Physical interfaces only: those backed by a device. Addresses and MACs are left out.
  local interface name speed
  for interface in /sys/class/net/*; do
    [[ -e "$interface/device" ]] || continue
    name="$(basename "$interface")"
    emit "hardware.network_interfaces.$name.driver" "$(basename "$(readlink -f "$interface/device/driver")")"
    emit "hardware.network_interfaces.$name.wireless" "$(boolean test -d "$interface/wireless")"
    speed="$(cat "$interface/speed" 2> /dev/null)"
    [[ "$speed" =~ ^[0-9]+$ && "$speed" -gt 0 ]] && emit "hardware.network_interfaces.$name.speed_mbps" "$speed"
  done
}

function probe_os() {
  progress os
  (
    # shellcheck disable=SC1091
    . /etc/os-release
    emit os.pretty_name "${PRETTY_NAME:-}"
    emit os.id "${ID:-}"
    emit os.version_id "${VERSION_ID:-}"
    emit os.codename "${VERSION_CODENAME:-}"
  )
  emit os.kernel_release "$(uname -r)"
  emit os.kernel_build "$(uname -v)"
  emit os.boot_cmdline "$(cat /proc/cmdline)"
  emit os.init "$(readlink -f /proc/1/exe)"
  # anthill build refuses a binary that needs a newer glibc than the hosts'.
  emit os.glibc "$(ldd --version 2> /dev/null | head -n 1 | grep -oE '[0-9]+\.[0-9]+$')"
  emit os.dpkg_architecture "$(dpkg --print-architecture 2> /dev/null)"
  emit os.bash "$BASH_VERSION"
}

function probe_kernel() {
  progress kernel
  local config="" source=""
  if [[ -r "/boot/config-$(uname -r)" ]]; then
    source="/boot/config-$(uname -r)"
    config="$(cat "$source")"
  elif [[ -r /proc/config.gz ]]; then
    source=/proc/config.gz
    config="$(zcat /proc/config.gz)"
  fi
  emit kernel.config_source "${source:-none}"
  local option value
  if [[ -n "$config" ]]; then
    for option in CONFIG_BPF_SYSCALL CONFIG_CGROUP_BPF CONFIG_BPF_JIT CONFIG_BPF_JIT_ALWAYS_ON \
      CONFIG_BPF_EVENTS CONFIG_PERF_EVENTS CONFIG_TRACEPOINTS CONFIG_DEBUG_INFO_BTF \
      CONFIG_IKCONFIG_PROC CONFIG_MEMCG CONFIG_USER_NS CONFIG_SECCOMP CONFIG_SECURITY_LOCKDOWN_LSM \
      CONFIG_TUN CONFIG_WIREGUARD CONFIG_NF_TABLES CONFIG_BTRFS_FS CONFIG_NETCONSOLE; do
      value="$(grep -E "^${option}=" <<< "$config" | cut -d= -f2-)"
      if [[ -z "$value" ]]; then
        grep -qE "^# ${option} is not set" <<< "$config" && value=n || value=unknown
      fi
      emit "kernel.config.$option" "$value"
    done
  fi
  # Named by their /proc/sys paths: a sysctl's own dots would nest it.
  local sysctl
  for sysctl in net/core/bpf_jit_enable kernel/unprivileged_bpf_disabled kernel/perf_event_paranoid; do
    emit "kernel.sysctl.$sysctl" "$(cat "/proc/sys/$sysctl" 2> /dev/null || echo absent)"
  done
  # Without the lockdown LSM there's no file, and nothing locked down.
  if [[ -r /sys/kernel/security/lockdown ]]; then
    emit kernel.lockdown "$(sed -nE 's/.*\[([a-z]+)\].*/\1/p' /sys/kernel/security/lockdown)"
  else
    emit kernel.lockdown "no lockdown LSM"
  fi
  tr ',' '\n' < /sys/kernel/security/lsm 2> /dev/null | emit_lines kernel.lsm
  emit kernel.btf "$(boolean test -e /sys/kernel/btf/vmlinux)"
}

function probe_cgroups() {
  progress cgroups
  emit cgroups.filesystem "$(stat -fc %T /sys/fs/cgroup)"
  tr ' ' '\n' < /sys/fs/cgroup/cgroup.controllers 2> /dev/null | sort | emit_lines cgroups.controllers
}

function probe_tracefs() {
  progress tracefs
  local path="" candidate
  for candidate in /sys/kernel/tracing /sys/kernel/debug/tracing; do
    if [[ -d "$candidate/events" ]]; then
      path="$candidate"
      break
    fi
  done
  emit tracefs.path "${path:-none}"
  # The events ant-following-trails attaches to.
  emit tracefs.events.cgroup:cgroup_mkdir "$(boolean test -n "$path" -a -e "$path/events/cgroup/cgroup_mkdir/id")"
}

function probe_ebpf() {
  progress ebpf
  # systemd's IPAccounting= attaches cgroup_skb eBPF programs to a unit's cgroup and counts what it
  # sends, which is ant-following-trails' kernel path. The unit sends one UDP packet to loopback.
  if [[ ! -d /run/systemd/system ]]; then
    feature ebpf.features.cgroup_skb_egress skipped "systemd isn't running as init"
    return
  fi
  local unit=probe-host-cgroup-skb-egress.service
  units+=("$unit")
  {
    echo "[Service]"
    echo "Type=oneshot"
    echo "RemainAfterExit=yes"
    echo "IPAccounting=yes"
    echo "ExecStart=/bin/bash -c 'echo probe > /dev/udp/127.0.0.1/9'"
  } > "/run/systemd/system/$unit"
  systemctl daemon-reload
  systemctl start "$unit" 2> /dev/null
  local bytes
  bytes="$(systemctl show -p IPEgressBytes --value "$unit")"
  if [[ "$bytes" =~ ^[0-9]+$ && "$bytes" -gt 0 && "$bytes" != 18446744073709551615 ]]; then
    feature ebpf.features.cgroup_skb_egress pass "counted $bytes bytes"
  else
    feature ebpf.features.cgroup_skb_egress fail "IPEgressBytes=$bytes"
  fi
}

function probe_systemd() {
  progress systemd
  if ! command -v systemctl > /dev/null; then
    emit systemd.installed false
    return
  fi
  emit systemd.installed true
  emit systemd.version "$(systemctl --version | head -n 1 | sed 's/^systemd //')"
  emit systemd.systemd_creds_binary "$(boolean command -v systemd-creds)"

  local probe_dir expected plain grep_bin check by_name
  probe_dir="$(mktemp -d /run/probe-host.XXXXXX)"
  cleanup_dirs+=("$probe_dir")
  expected="typesofants-probe-$RANDOM$RANDOM"
  plain="$probe_dir/plain"
  printf '%s' "$expected" > "$plain"
  grep_bin="$(command -v grep)"
  check="$grep_bin -qxF $expected \${TYPESOFANTS_SECRET_DIR}/probe"
  # %n is the full unit name, a specifier every systemd has, so these isolate the feature from %d.
  by_name="Environment=TYPESOFANTS_SECRET_DIR=/run/credentials/%n"
  local f=systemd.features

  unit_probe "$f.load_credential" load_credential "$check" "LoadCredential=probe:$plain" "$by_name"
  unit_probe "$f.load_credential_dynamic_user" load_credential_dynamic_user "$check" \
    "LoadCredential=probe:$plain" "$by_name" "DynamicUser=yes"
  unit_probe "$f.specifier_d" specifier_d "$check" \
    "LoadCredential=probe:$plain" "Environment=TYPESOFANTS_SECRET_DIR=%d"
  unit_probe "$f.load_credential_encrypted_plaintext" load_credential_encrypted_plaintext "$check" \
    "LoadCredentialEncrypted=probe:$plain" "$by_name"

  local name
  if ! command -v systemd-creds > /dev/null; then
    for name in load_credential_encrypted load_credential_encrypted_dynamic_user; do
      feature "$f.$name" skipped "no systemd-creds binary"
    done
    return
  fi
  systemd-creds has-tpm2 2>&1 | emit_lines systemd.tpm2
  local encrypt_out
  if ! encrypt_out="$(systemd-creds encrypt --name=probe --with-key=host "$plain" "$probe_dir/probe.cred" 2>&1)"; then
    for name in load_credential_encrypted load_credential_encrypted_dynamic_user; do
      feature "$f.$name" skipped "systemd-creds encrypt --with-key=host failed: $encrypt_out"
    done
    return
  fi
  unit_probe "$f.load_credential_encrypted" load_credential_encrypted "$check" \
    "LoadCredentialEncrypted=probe:$probe_dir/probe.cred" "$by_name"
  unit_probe "$f.load_credential_encrypted_dynamic_user" load_credential_encrypted_dynamic_user "$check" \
    "LoadCredentialEncrypted=probe:$probe_dir/probe.cred" "$by_name" "DynamicUser=yes"
}

compose=()

function probe_docker() {
  progress docker
  local docker_bin
  docker_bin="$(command -v docker || true)"
  [[ -z "$docker_bin" && -x /snap/bin/docker ]] && docker_bin=/snap/bin/docker
  if [[ -z "$docker_bin" ]]; then
    emit docker.installed false
    return
  fi
  emit docker.installed true
  emit docker.docker_bin "$docker_bin"
  local snap_line
  snap_line="$(snap list docker 2> /dev/null | tail -n +2 | head -n 1)"
  if [[ -n "$snap_line" ]]; then
    emit docker.install snap
    read -r name version revision channel publisher _ <<< "$snap_line"
    emit docker.snap.version "$version"
    emit docker.snap.revision "$revision"
    emit docker.snap.channel "$channel"
    emit docker.snap.publisher "${publisher%%[^a-zA-Z0-9-]*}"
  else
    emit docker.install package
  fi
  emit docker.client_version "$("$docker_bin" version --format '{{.Client.Version}}' 2>&1)"
  emit docker.server_version "$("$docker_bin" info --format '{{.ServerVersion}}' 2>&1)"
  emit docker.root_dir "$("$docker_bin" info --format '{{.DockerRootDir}}' 2>&1)"
  emit docker.cgroup_driver "$("$docker_bin" info --format '{{.CgroupDriver}}' 2>&1)"
  emit docker.cgroup_version "$("$docker_bin" info --format '{{.CgroupVersion}}' 2>&1)"
  "$docker_bin" info --format '{{range .SecurityOptions}}{{println .}}{{end}}' 2>&1 | emit_lines docker.security_options

  # Deployed units call /snap/bin/docker-compose, so it comes first.
  if [[ -x /snap/bin/docker-compose ]]; then
    compose=(/snap/bin/docker-compose)
  elif command -v docker-compose > /dev/null; then
    compose=("$(command -v docker-compose)")
  else
    compose=("$docker_bin" compose)
  fi
  emit docker.compose_bin "${compose[*]}"
  emit docker.compose_version "$("${compose[@]}" version --short 2>&1)"

  getent group docker | cut -d: -f4 | tr ',' '\n' | sort | emit_lines docker.docker_group_members
  local dockerd_pid
  dockerd_pid="$(pidof dockerd | awk '{ print $1 }')"
  [[ -n "$dockerd_pid" ]] && tr '\0' '\n' < "/proc/$dockerd_pid/cmdline" | tail -n +2 | emit_lines docker.dockerd_flags
  local process
  for process in dockerd containerd docker-proxy; do
    ps -o user= -C "$process" | sort -u | emit_lines "docker.process_users.$process"
  done
  [[ -S /var/run/docker.sock ]] && emit docker.socket.group "$(stat -c %G /var/run/docker.sock)"

  # Where a container's cgroup is, its id written as <id>, as ant-following-trails names it.
  local container pid
  container="$("$docker_bin" ps -q --no-trunc | head -n 1)"
  if [[ -n "$container" ]]; then
    pid="$("$docker_bin" inspect -f '{{.State.Pid}}' "$container")"
    emit docker.container_cgroup "$(head -n 1 "/proc/$pid/cgroup" | sed "s/$container/<id>/")"
  fi

  probe_docker_features "$docker_bin"
}

function probe_docker_features() {
  local docker_bin="$1"
  local f=docker.features
  local names=(bind_mount_run_dir bind_mount_credential compose_secret_baseline compose_secret_credential)
  local name

  # A local image that has `cat`, never pulled.
  local image="" candidate
  while read -r candidate; do
    [[ "$candidate" == *"<none>"* ]] && continue
    if timeout 60 "$docker_bin" run --rm --network none --entrypoint cat "$candidate" /etc/hostname > /dev/null 2>&1; then
      image="$candidate"
      break
    fi
  done < <("$docker_bin" images --format '{{.Repository}}:{{.Tag}}' | head -n 10)
  if [[ -z "$image" ]]; then
    for name in "${names[@]}"; do feature "$f.$name" skipped "no local image with cat among the first 10"; done
    return
  fi
  emit docker.test_image "$image"
  local ant_home
  ant_home="$(getent passwd ant | cut -d: -f6)"
  if [[ -z "$ant_home" ]]; then
    for name in "${names[@]}"; do feature "$f.$name" skipped "no ant user, whose home compose projects live in"; done
    return
  fi

  local probe_dir compose_dir expected grep_bin
  probe_dir="$(mktemp -d /run/probe-host.XXXXXX)"
  # Compose projects live under /home/ant/service. A strictly confined snap only reads non-hidden
  # paths under /home, so this mirrors that, not /run or /tmp.
  compose_dir="$(mktemp -d "$ant_home/probe-host-XXXXXX")"
  cleanup_dirs+=("$probe_dir" "$compose_dir")
  expected="typesofants-probe-$RANDOM$RANDOM"
  printf '%s' "$expected" > "$probe_dir/plain"
  printf '%s' "$expected" > "$compose_dir/plain.secret"
  chmod 0600 "$probe_dir/plain" "$compose_dir/plain.secret"
  grep_bin="$(command -v grep)"

  function check() {
    echo "/bin/sh -c '$1 | $grep_bin -qxF $expected'"
  }

  function compose_project() {
    local dir="$compose_dir/$1"
    mkdir -p "$dir"
    compose_projects+=("$dir")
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
    file: "$2"
YAML
    echo "$dir"
  }

  local credential=/run/credentials/probe-host-%s.service/probe
  # shellcheck disable=SC2059
  unit_probe "$f.bind_mount_run_dir" bind_mount_run_dir "$(check \
    "$docker_bin run --rm --network none --entrypoint cat -v $probe_dir/plain:/run/secrets/probe:ro $image /run/secrets/probe")"
  # shellcheck disable=SC2059
  unit_probe "$f.bind_mount_credential" bind_mount_credential "$(check \
    "$docker_bin run --rm --network none --entrypoint cat -v $(printf "$credential" bind-mount-credential):/run/secrets/probe:ro $image /run/secrets/probe")" \
    "LoadCredential=probe:$probe_dir/plain"
  local baseline from_credential
  baseline="$(compose_project baseline "$compose_dir/plain.secret")"
  unit_probe "$f.compose_secret_baseline" compose_secret_baseline "$(check "cd $baseline && ${compose[*]} run --rm -T probe")"
  # shellcheck disable=SC2059
  from_credential="$(compose_project credential "$(printf "$credential" compose-secret-credential)")"
  unit_probe "$f.compose_secret_credential" compose_secret_credential \
    "$(check "cd $from_credential && ${compose[*]} run --rm -T probe")" "LoadCredential=probe:$probe_dir/plain"
}

function probe_journald() {
  progress journald
  emit journald.persistent_dir "$(boolean test -d /var/log/journal)"
  grep -sH '^Storage=' /etc/systemd/journald.conf /etc/systemd/journald.conf.d/*.conf | emit_lines journald.storage_settings
  emit journald.ant_reads_system_journal "$(boolean grep -qwE 'systemd-journal|adm' <<< "$(id -nG ant 2> /dev/null)")"
}

function probe_sshd() {
  progress sshd
  local config
  if ! config="$(sshd -T 2>&1)"; then
    emit sshd.error "$config"
    return
  fi
  emit sshd.includes_sshd_config_d "$(boolean grep -qE '^\s*Include\s+/etc/ssh/sshd_config\.d/' /etc/ssh/sshd_config)"
  local dropin=/etc/ssh/sshd_config.d/00-typesofants.conf
  [[ -e "$dropin" ]] && emit sshd.dropin "$dropin"
  local key
  for key in passwordauthentication permitrootlogin permitemptypasswords pubkeyauthentication kbdinteractiveauthentication; do
    emit "sshd.effective.$key" "$(awk -v k="$key" '$1 == k { print tolower($2); exit }' <<< "$config")"
  done
  awk '$1 == "allowusers" { for (i = 2; i <= NF; i++) print $i }' <<< "$config" | sort | emit_lines sshd.effective.allowusers
  awk '$1 == "port" { print $2 }' <<< "$config" | sort -n | emit_lines sshd.listen_ports
  local authorized
  authorized="$(getent passwd ant | cut -d: -f6)/.ssh/authorized_keys"
  local bits fingerprint rest index=0
  while read -r bits fingerprint rest; do
    [[ -n "$fingerprint" ]] || continue
    emit "sshd.authorized_keys.$index.bits" "$bits"
    emit "sshd.authorized_keys.$index.fingerprint" "$fingerprint"
    emit "sshd.authorized_keys.$index.type" "$(sed -nE 's/.*\(([A-Z0-9-]+)\)$/\1/p' <<< "$rest")"
    emit "sshd.authorized_keys.$index.comment" "$(sed -E 's/ \([A-Z0-9-]+\)$//' <<< "$rest")"
    index=$((index + 1))
  done < <(ssh-keygen -lf "$authorized" 2> /dev/null)
}

function probe_access() {
  progress access
  if ! getent passwd ant > /dev/null; then
    emit access.ant_user false
    return
  fi
  emit access.ant_user true
  emit access.ant_shell "$(getent passwd ant | cut -d: -f7)"
  id -nG ant | tr ' ' '\n' | sort | emit_lines access.ant_groups
  local sudo
  sudo="$(sudo -l -U ant 2> /dev/null)"
  if grep -q NOPASSWD <<< "$sudo"; then
    emit access.ant_sudo passwordless
  elif grep -q '(ALL' <<< "$sudo"; then
    emit access.ant_sudo "requires password"
  else
    emit access.ant_sudo none
  fi
}

function probe_firewall() {
  progress firewall
  emit firewall.ufw "$(ufw status 2> /dev/null | head -n 1 | sed 's/^Status: *//')"
  nft list tables 2> /dev/null | sort | emit_lines firewall.nft_tables
  emit firewall.iptables "$(iptables -V 2> /dev/null)"
}

function probe_dns() {
  progress dns
  emit dns.resolv_conf "$(readlink -f /etc/resolv.conf)"
  awk '$1 == "nameserver" { print $2 }' /etc/resolv.conf | emit_lines dns.nameservers
  emit dns.systemd_resolved "$(boolean systemctl -q is-active systemd-resolved)"
}

function probe_time() {
  progress time
  local unit
  for unit in systemd-timesyncd chrony chronyd ntp ntpd; do
    systemctl -q is-active "$unit" 2> /dev/null && emit "time.sync_services[]" "$unit"
  done
  emit time.timezone "$(timedatectl show -p Timezone --value 2> /dev/null)"
}

function probe_network() {
  progress network
  local dev gateway
  read -r gateway dev < <(ip route show default | awk '{ for (i = 1; i < NF; i++) { if ($i == "via") g = $(i + 1); if ($i == "dev") d = $(i + 1) } print g, d; exit }')
  [[ -n "$dev" ]] || return
  emit network.default_interface "$dev"
  emit network.gateway "$gateway"
  ip -4 -o addr show dev "$dev" | awk '{ print $4 }' | emit_lines network.ipv4
  emit network.ipv6_global "$(boolean test -n "$(ip -6 -o addr show dev "$dev" scope global)")"
}

probe_meta
probe_hardware
probe_os
probe_kernel
probe_cgroups
probe_tracefs
probe_ebpf
probe_systemd
probe_docker
probe_journald
probe_sshd
probe_access
probe_firewall
probe_dns
probe_time
probe_network
