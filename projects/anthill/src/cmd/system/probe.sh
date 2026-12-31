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
# use anyway. Every throwaway unit, directory and compose project is removed on exit, and every
# kernel setting a measurement changes, like the CPU frequency governor, is set back.
#
# Measurements are under `performance_approximately`, and the host's state when probed under
# `health`: both change from one probe to the next, unlike the rest. Measurements are rounded to two
# significant digits, so noise alone changes them less often.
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
# Kernel settings a measurement changed, each `path<TAB>value before`, set back in reverse order.
restores=()

# Writes a kernel setting under /sys, keeping what it was so cleanup sets it back.
function set_sys() {
  local path="$1"
  local value="$2"
  local before
  before="$(cat "$path" 2> /dev/null)" || return 1
  restores+=("$path"$'\t'"$before")
  { echo "$value" > "$path"; } 2> /dev/null
}

# Sets back every setting set_sys changed.
function restore_sys() {
  local index entry
  for ((index = ${#restores[@]} - 1; index >= 0; index--)); do
    entry="${restores[$index]}"
    { echo "${entry#*$'\t'}" > "${entry%%$'\t'*}"; } 2> /dev/null
  done
  restores=()
}

function cleanup() {
  local unit dir project
  restore_sys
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
    [[ "$TYPE" == disk ]] && probe_disk "$NAME"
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
    probe_link "$name"
  done
}

# A disk's identity and queue: an SD card's name, maker and date say which card it is, and the I/O
# scheduler and read-ahead what every read and write on it goes through.
function probe_disk() {
  local name="$1"
  local block="/sys/block/$name"
  local key="hardware.block_devices.$name"
  local field value
  # SD and eMMC cards. manfid and oemid are hexadecimal, date is month/year of making.
  for field in type name manfid oemid date; do
    value="$(cat "$block/device/$field" 2> /dev/null)"
    [[ -n "$value" ]] && emit "$key.card.$field" "$value"
  done
  value="$(sed -nE 's/.*\[([^]]+)\].*/\1/p' "$block/queue/scheduler" 2> /dev/null)"
  [[ -n "$value" ]] && emit "$key.scheduler" "$value"
  value="$(cat "$block/queue/read_ahead_kb" 2> /dev/null)"
  [[ -n "$value" ]] && emit "$key.read_ahead_kb" "$value"
  value="$(cat "$block/queue/discard_max_bytes" 2> /dev/null)"
  [[ -n "$value" ]] && emit "$key.discard" "$([[ "$value" -gt 0 ]] && echo true || echo false)"
}

# How a wired link runs: half duplex or Energy-Efficient Ethernet, which sleeps the link between
# packets, add latency to every round trip.
function probe_link() {
  local name="$1"
  local key="hardware.network_interfaces.$name"
  local value
  value="$(cat "/sys/class/net/$name/duplex" 2> /dev/null)"
  [[ -n "$value" && "$value" != unknown ]] && emit "$key.duplex" "$value"
  emit "$key.mtu" "$(cat "/sys/class/net/$name/mtu" 2> /dev/null)"
  if command -v ethtool > /dev/null; then
    value="$(ethtool --show-eee "$name" 2> /dev/null | sed -nE 's/^\s*EEE status:\s*//p')"
    emit "$key.energy_efficient_ethernet" "${value:-unsupported}"
  fi
}

function probe_power() {
  progress power
  local cpus=(/sys/devices/system/cpu/cpu[0-9]*)
  local policy=/sys/devices/system/cpu/cpu0/cpufreq
  if [[ -d "$policy" ]]; then
    emit power.cpufreq.driver "$(cat "$policy/scaling_driver")"
    cat "${cpus[@]/%//cpufreq/scaling_governor}" 2> /dev/null | sort -u | emit_lines power.cpufreq.governors
    tr ' ' '\n' < "$policy/scaling_available_governors" | sort | emit_lines power.cpufreq.available_governors
    cat "${cpus[@]/%//cpufreq/scaling_min_freq}" 2> /dev/null |
      awk '{ print int($1 / 1000) }' | sort -un | emit_lines power.cpufreq.min_mhz
    cat "${cpus[@]/%//cpufreq/scaling_max_freq}" 2> /dev/null |
      awk '{ print int($1 / 1000) }' | sort -un | emit_lines power.cpufreq.max_mhz
    tr ' ' '\n' < "$policy/scaling_available_frequencies" 2> /dev/null |
      awk 'NF { print int($1 / 1000) }' | sort -n | emit_lines power.cpufreq.available_mhz
    emit power.cpufreq.transition_latency_ns "$(cat "$policy/cpuinfo_transition_latency" 2> /dev/null)"
    # How often schedutil may change the frequency, once per policy or for all of them.
    local rate
    rate="$(cat "$policy/schedutil/rate_limit_us" /sys/devices/system/cpu/cpufreq/schedutil/rate_limit_us 2> /dev/null | head -n 1)"
    [[ -n "$rate" ]] && emit power.cpufreq.schedutil_rate_limit_us "$rate"
  else
    emit power.cpufreq.driver none
  fi

  local cpuidle=/sys/devices/system/cpu/cpuidle
  if [[ -d "$cpuidle" ]]; then
    emit power.cpuidle.driver "$(cat "$cpuidle/current_driver" 2> /dev/null)"
    emit power.cpuidle.governor "$(cat "$cpuidle/current_governor" "$cpuidle/current_governor_ro" 2> /dev/null | head -n 1)"
    # Each idle state a CPU can sleep in, and how long it takes to wake from it.
    local state index
    for state in /sys/devices/system/cpu/cpu0/cpuidle/state*; do
      [[ -d "$state" ]] || continue
      index="$(basename "$state")"
      emit "power.cpuidle.states.$index.name" "$(cat "$state/name")"
      emit "power.cpuidle.states.$index.exit_latency_us" "$(cat "$state/latency")"
      emit "power.cpuidle.states.$index.target_residency_us" "$(cat "$state/residency")"
      emit "power.cpuidle.states.$index.disabled" "$([[ "$(cat "$state/disable")" == 1 ]] && echo true || echo false)"
    done
  fi

  # Where each sensor trips, which is when the kernel slows the CPU down. Their temperatures are
  # under health.
  local zone type trip
  for zone in /sys/class/thermal/thermal_zone*; do
    [[ -e "$zone/type" ]] || continue
    type="$(cat "$zone/type")"
    for trip in "$zone"/trip_point_*_temp; do
      [[ -e "$trip" ]] || continue
      emit "power.thermal.$type.trips[]" \
        "$(cat "${trip%_temp}_type") $(awk '{ print int($1 / 1000) }' "$trip")C"
    done
  done
}

function probe_memory() {
  progress memory
  # Swap and where it lives: a partition or file on an SD card is far slower than zram.
  local filename type size priority index=0
  while read -r filename type size _ priority; do
    emit "memory.swaps.$index.filename" "$filename"
    emit "memory.swaps.$index.type" "$type"
    emit "memory.swaps.$index.size_mib" "$((size / 1024))"
    emit "memory.swaps.$index.priority" "$priority"
    index=$((index + 1))
  done < <(tail -n +2 /proc/swaps)
  emit memory.transparent_hugepages "$(sed -nE 's/.*\[([^]]+)\].*/\1/p' /sys/kernel/mm/transparent_hugepage/enabled 2> /dev/null)"
  emit memory.zswap "$(cat /sys/module/zswap/parameters/enabled 2> /dev/null || echo absent)"
  local sysctl
  for sysctl in vm/swappiness vm/vfs_cache_pressure vm/overcommit_memory vm/dirty_ratio \
    vm/dirty_background_ratio vm/dirty_expire_centisecs vm/min_free_kbytes; do
    emit "memory.sysctl.$sysctl" "$(cat "/proc/sys/$sysctl" 2> /dev/null || echo absent)"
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
      CONFIG_TUN CONFIG_WIREGUARD CONFIG_NF_TABLES CONFIG_BTRFS_FS CONFIG_NETCONSOLE \
      CONFIG_NFT_QUEUE CONFIG_NETFILTER_NETLINK_QUEUE CONFIG_NF_CONNTRACK CONFIG_KPROBES \
      CONFIG_KPROBE_EVENTS CONFIG_FTRACE_SYSCALLS CONFIG_HZ CONFIG_NO_HZ_IDLE CONFIG_NO_HZ_FULL \
      CONFIG_PREEMPT_NONE CONFIG_PREEMPT_VOLUNTARY CONFIG_PREEMPT CONFIG_PREEMPT_DYNAMIC \
      CONFIG_CPU_FREQ_DEFAULT_GOV_SCHEDUTIL CONFIG_CPU_FREQ_DEFAULT_GOV_PERFORMANCE \
      CONFIG_CPU_FREQ_DEFAULT_GOV_ONDEMAND CONFIG_ZRAM CONFIG_ZSWAP CONFIG_ZSWAP_ZPOOL_DEFAULT \
      CONFIG_Z3FOLD CONFIG_ZSMALLOC CONFIG_ZBUD CONFIG_SLUB \
      CONFIG_SLAB_MERGE_DEFAULT CONFIG_SLUB_DEBUG CONFIG_MEM_ALLOC_PROFILING; do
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
  emit kernel.clocksource "$(cat /sys/devices/system/clocksource/clocksource0/current_clocksource 2> /dev/null)"
  # The full preemption model chosen at boot, when the kernel can switch between them.
  local preempt
  preempt="$(sed -nE 's/.*\(([a-z]+)\).*/\1/p' /sys/kernel/debug/sched/preempt 2> /dev/null)"
  [[ -n "$preempt" ]] && emit kernel.preempt "$preempt"
  # Mitigations for CPU vulnerabilities, which make every syscall and context switch cost more.
  local vulnerability
  for vulnerability in /sys/devices/system/cpu/vulnerabilities/*; do
    [[ -r "$vulnerability" ]] || continue
    emit "kernel.cpu_vulnerabilities.$(basename "$vulnerability")" "$(cat "$vulnerability")"
  done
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

# What an eBPF program can learn of the slab allocator. `slab.tracepoints` lists each kmem
# tracepoint's fields, like whether an allocation names its cache. `slab.merging` says whether SLUB
# merges caches of one object size and flags, under the first one's name in /proc/slabinfo, so that
# a cache's line can count another's objects; slab_nomerge on the kernel's command line stops it.
function probe_slab() {
  progress slab
  local tracing="" candidate event
  for candidate in /sys/kernel/tracing /sys/kernel/debug/tracing; do
    [[ -d "$candidate/events" ]] && tracing="$candidate" && break
  done
  for event in kmem_cache_alloc kmem_cache_free; do
    if [[ -n "$tracing" && -r "$tracing/events/kmem/$event/format" ]]; then
      sed -n 's/^[[:space:]]*field:.*[ *]\([A-Za-z_][A-Za-z0-9_]*\);.*/\1/p' "$tracing/events/kmem/$event/format" \
        | grep -v '^common_' | emit_lines "slab.tracepoints.$event.fields"
    else
      feature "slab.tracepoints.$event" unsupported "no events/kmem/$event in tracefs"
    fi
  done
  if grep -qwE 'sla[bu]_nomerge' /proc/cmdline; then
    emit slab.merging "off, by the kernel's command line"
  elif grep -qwE 'sla[bu]_merge' /proc/cmdline; then
    emit slab.merging "on, by the kernel's command line"
  else
    emit slab.merging "the kernel's default, CONFIG_SLAB_MERGE_DEFAULT"
  fi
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
  local names=(bind_mount_run_dir bind_mount_credential compose_secret_baseline compose_secret_credential
    compose_config_hash compose_recreates_only_changed)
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

  probe_compose_convergence "$docker_bin" "$image" "$compose_dir"
}

# What ant-host-agent relies on to leave a database running through a deploy that changes only
# its hand: a version's `compose up -d`, from its own installation, recreates only the containers
# whose config or image changed, and the unit's attached `compose up`, from the version before,
# keeps running. `config --hash` is how Compose decides, from each container's config-hash label.
function probe_compose_convergence() {
  local docker_bin="$1"
  local image="$2"
  local compose_dir="$3"
  local f=docker.features
  local project="probe-host-converge-$RANDOM$RANDOM"
  local before="$compose_dir/converge-before"
  local after="$compose_dir/converge-after"
  local version
  for version in before after; do
    mkdir -p "$compose_dir/converge-$version"
    # Both versions are one project, as each installation's is, which cleanup takes down.
    cat > "$compose_dir/converge-$version/docker-compose.yml" << YAML
name: $project

services:
  unchanged:
    image: "$image"
    entrypoint: ["sleep", "infinity"]
    network_mode: none
  changed:
    image: "$image"
    entrypoint: ["sleep", "infinity"]
    network_mode: none
    environment:
      PROBE_VERSION: "$version"
YAML
  done
  compose_projects+=("$before")

  (cd "$before" && "${compose[@]}" up > /dev/null 2>&1) &
  local attached=$!
  id_of() { "$docker_bin" ps -q --filter "label=com.docker.compose.project=$project" --filter "label=com.docker.compose.service=$1"; }
  local waited=0
  until [[ -n "$(id_of unchanged)" && -n "$(id_of changed)" ]] || ((waited >= 60)); do
    sleep 1
    waited=$((waited + 1))
  done
  if [[ -z "$(id_of unchanged)" || -z "$(id_of changed)" ]]; then
    feature "$f.compose_config_hash" fail "the project's containers didn't start in 60s"
    feature "$f.compose_recreates_only_changed" fail "the project's containers didn't start in 60s"
    kill "$attached" 2> /dev/null
    return
  fi

  local label hash
  label="$("$docker_bin" inspect -f '{{index .Config.Labels "com.docker.compose.config-hash"}}' "$(id_of changed)")"
  hash="$(cd "$before" && "${compose[@]}" config --hash changed 2>&1 | awk '{ print $2 }')"
  if [[ -n "$label" && "$hash" == "$label" ]]; then
    feature "$f.compose_config_hash" pass
  else
    feature "$f.compose_config_hash" fail "config --hash gave '$hash', the container's label is '$label'"
  fi

  local unchanged_before changed_before output
  unchanged_before="$(id_of unchanged)"
  changed_before="$(id_of changed)"
  if ! output="$(cd "$after" && "${compose[@]}" up -d 2>&1)"; then
    feature "$f.compose_recreates_only_changed" fail "$(tail -n 3 <<< "$output")"
  elif [[ "$(id_of unchanged)" != "$unchanged_before" ]]; then
    feature "$f.compose_recreates_only_changed" fail "the unchanged container was recreated"
  elif [[ "$(id_of changed)" == "$changed_before" ]]; then
    feature "$f.compose_recreates_only_changed" fail "the changed container wasn't recreated"
  elif ! kill -0 "$attached" 2> /dev/null; then
    feature "$f.compose_recreates_only_changed" fail "the attached compose up exited"
  else
    feature "$f.compose_recreates_only_changed" pass
  fi
  kill "$attached" 2> /dev/null
  wait "$attached" 2> /dev/null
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

# Prints a measurement's p50 and p90 in milliseconds, from the timings in ms on stdin, one per line,
# or nothing without any.
function quantiles() {
  python3 -c '
import sys
times = sorted(float(line) for line in sys.stdin if line.strip())
if not times:
    sys.exit()
def approx(ms):
    rounded = float("%.2g" % ms)
    return "%d" % rounded if rounded >= 10 else "%.2g" % rounded
print(approx(times[len(times) // 2]), approx(times[int(len(times) * 0.9)]))
'
}

# Times a small burst of CPU work, about 1.5ms at a Cortex-A53's full speed like a request's share
# of a service's work, on the last CPU: back to back, or each after 300ms idle, like requests
# arriving apart. Prints one time in ms per line.
function cpu_bursts() {
  python3 - "$1" << 'PY'
import os, sys, time
os.sched_setaffinity(0, {max(os.sched_getaffinity(0))})
def burst():
    start = time.perf_counter()
    x = 0
    for i in range(2000):
        x += i * i
    return (time.perf_counter() - start) * 1000
for _ in range(5):
    burst()
for _ in range(25):
    if sys.argv[1] == "after_idle":
        time.sleep(0.3)
    print(burst())
PY
}

# Emits the p50 and p90 of a burst measurement: emit_bursts <key> <back_to_back|after_idle>
function emit_bursts() {
  local p50 p90
  read -r p50 p90 < <(cpu_bursts "$2" | quantiles)
  emit "$1.p50" "$p50"
  emit "$1.p90" "$p90"
}

# Whether python3 is there to time with, emitting why not under `key` when it isn't.
function can_time() {
  command -v python3 > /dev/null && return 0
  emit "$1.skipped" "no python3 to time with"
  return 1
}

function probe_performance_cpu() {
  progress performance_approximately.cpu
  local p=performance_approximately
  can_time "$p.cpu" || return

  # One core's speed: the same work for everyone, so hosts compare.
  emit "$p.cpu.single_core_ms" "$(python3 -c '
import time
start = time.perf_counter()
x = 0
for i in range(2000000):
    x += i * i
print("%.2g" % ((time.perf_counter() - start) * 1000))
' | awk '{ printf "%d\n", $1 }')"

  # How much slower work is when it arrives after idle, as requests do: the CPU has slowed down or
  # gone to sleep, and the burst may end before it's up to speed. The same with the performance
  # governor, which keeps every CPU at its top frequency, and with the deep idle states, those
  # taking over 100us to wake from, turned off. Each is set back right after.
  local b="$p.cpu.burst_ms"
  emit_bursts "$b.back_to_back" back_to_back
  emit_bursts "$b.after_idle" after_idle

  local cpus=(/sys/devices/system/cpu/cpu[0-9]*)
  local cpu state can_govern=false can_idle=false
  grep -qw performance /sys/devices/system/cpu/cpu0/cpufreq/scaling_available_governors 2> /dev/null && can_govern=true
  local deep=()
  for state in /sys/devices/system/cpu/cpu0/cpuidle/state*; do
    [[ -d "$state" && "$(cat "$state/latency")" -gt 100 ]] && deep+=("$(basename "$state")")
  done
  [[ ${#deep[@]} -gt 0 ]] && can_idle=true

  function performance_governor() {
    for cpu in "${cpus[@]}"; do
      set_sys "$cpu/cpufreq/scaling_governor" performance || return 1
    done
  }
  function no_deep_idle() {
    for cpu in "${cpus[@]}"; do
      for state in "${deep[@]}"; do
        set_sys "$cpu/cpuidle/$state/disable" 1 || return 1
      done
    done
  }

  local governor_skip="" idle_skip=""
  [[ "$can_govern" == true ]] || governor_skip="no performance governor"
  [[ "$can_idle" == true ]] || idle_skip="no idle state taking over 100us to wake from"
  if [[ -z "$governor_skip" ]] && ! performance_governor; then
    governor_skip="couldn't set the performance governor"
  fi
  [[ -z "$governor_skip" ]] && emit_bursts "$b.after_idle_performance_governor" after_idle
  restore_sys
  if [[ -z "$idle_skip" ]] && ! no_deep_idle; then
    idle_skip="couldn't turn the deep idle states off"
  fi
  [[ -z "$idle_skip" ]] && emit_bursts "$b.after_idle_without_deep_idle" after_idle
  restore_sys
  if [[ -z "$governor_skip$idle_skip" ]] && performance_governor && no_deep_idle; then
    emit_bursts "$b.after_idle_performance_governor_without_deep_idle" after_idle
  fi
  restore_sys
  [[ -n "$governor_skip" ]] && emit "$b.after_idle_performance_governor.skipped" "$governor_skip"
  [[ -n "$idle_skip" ]] && emit "$b.after_idle_without_deep_idle.skipped" "$idle_skip"
  [[ -n "$governor_skip$idle_skip" ]] &&
    emit "$b.after_idle_performance_governor_without_deep_idle.skipped" "${governor_skip:-$idle_skip}"
}

function probe_performance_storage() {
  progress performance_approximately.storage
  local p=performance_approximately
  can_time "$p.storage" || return

  # A 4KiB write made durable on the root filesystem, what a database pays for every commit.
  local dir
  dir="$(mktemp -d /var/tmp/probe-host.XXXXXX)"
  cleanup_dirs+=("$dir")
  local p50 p90
  read -r p50 p90 < <(python3 - "$dir/fsync" << 'PY' | quantiles
import os, sys, time
fd = os.open(sys.argv[1], os.O_WRONLY | os.O_CREAT, 0o600)
block = os.urandom(4096)
for i in range(40):
    os.pwrite(fd, block, i * 4096)
    start = time.perf_counter()
    os.fsync(fd)
    print((time.perf_counter() - start) * 1000)
PY
  )
  emit "$p.storage.fsync_4k_ms.p50" "$p50"
  emit "$p.storage.fsync_4k_ms.p90" "$p90"
}

function probe_performance_network() {
  progress performance_approximately.network
  local p=performance_approximately
  can_time "$p.network" || return

  # The round trip to the router, the first hop of every request between hosts.
  local gateway
  gateway="$(ip route show default | awk '{ for (i = 1; i < NF; i++) if ($i == "via") { print $(i + 1); exit } }')"
  if [[ -n "$gateway" ]]; then
    local p50 p90
    read -r p50 p90 < <(ping -n -c 20 -i 0.2 "$gateway" 2> /dev/null |
      sed -nE 's/.*time=([0-9.]+) ms.*/\1/p' | quantiles)
    if [[ -n "$p50" ]]; then
      emit "$p.network.gateway_rtt_ms.p50" "$p50"
      emit "$p.network.gateway_rtt_ms.p90" "$p90"
    else
      emit "$p.network.gateway_rtt_ms.skipped" "no reply from $gateway"
    fi
  fi
}

function probe_health() {
  progress health
  emit health.uptime_days "$(awk '{ print int($1 / 86400) }' /proc/uptime)"
  emit health.load_average "$(cut -d' ' -f1-3 /proc/loadavg)"
  emit health.memory_available_mib "$(awk '/^MemAvailable:/ { print int($2 / 1024) }' /proc/meminfo)"
  emit health.swap_used_mib "$(awk '/^SwapTotal:/ { t = $2 } /^SwapFree:/ { f = $2 } END { print int((t - f) / 1024) }' /proc/meminfo)"
  # The share of the last 5 minutes some task waited on the CPU, memory or I/O.
  local resource kind
  for resource in cpu memory io; do
    for kind in some full; do
      [[ -r "/proc/pressure/$resource" ]] || continue
      emit "health.pressure.$resource.${kind}_avg300" \
        "$(awk -v k="$kind" '$1 == k { sub("avg300=", "", $4); print $4 }' "/proc/pressure/$resource")"
    done
  done
  local zone
  for zone in /sys/class/thermal/thermal_zone*; do
    [[ -e "$zone/temp" ]] || continue
    emit "health.thermal.$(cat "$zone/type")_celsius" "$(awk '{ print int($1 / 1000) }' "$zone/temp")"
  done
  systemctl --failed --plain --no-legend 2> /dev/null | awk '{ print $1 }' | emit_lines health.failed_units
  emit health.kernel_errors_this_boot "$(journalctl -k -b -p err --no-pager -q 2> /dev/null | wc -l)"
  emit health.oom_kills_this_boot "$(journalctl -k -b --no-pager -q 2> /dev/null | grep -c 'Out of memory: Killed process')"
  # A btrfs filesystem's error counters since they were last reset: corruption on an SD card shows
  # here first.
  local line device counter count
  if [[ "$(findmnt -n -o FSTYPE /)" == btrfs ]] && command -v btrfs > /dev/null; then
    while read -r line count; do
      device="$(sed -nE 's/^\[([^]]+)\].*/\1/p' <<< "$line")"
      counter="${line##*.}"
      emit "health.btrfs.$(basename "$device").$counter" "$count"
    done < <(btrfs device stats / 2> /dev/null)
  fi
}

# Each test, run in this order, as `<name> <function>`: a test writes only under the key it's named
# for, so `ah system probe --test <name>,...` runs some and replaces only their keys. The
# measurements come first, while nothing else the probe runs is busy on the host.
TESTS=(
  "performance_approximately.cpu probe_performance_cpu"
  "performance_approximately.storage probe_performance_storage"
  "performance_approximately.network probe_performance_network"
  "health probe_health"
  "hardware probe_hardware"
  "power probe_power"
  "memory probe_memory"
  "os probe_os"
  "kernel probe_kernel"
  "cgroups probe_cgroups"
  "tracefs probe_tracefs"
  "ebpf probe_ebpf"
  "slab probe_slab"
  "systemd probe_systemd"
  "docker probe_docker"
  "journald probe_journald"
  "sshd probe_sshd"
  "access probe_access"
  "firewall probe_firewall"
  "dns probe_dns"
  "time probe_time"
  "network probe_network"
)

# The tests named as arguments, every test without any.
function main() {
  local entry name function known selected
  for selected in "$@"; do
    known=false
    for entry in "${TESTS[@]}"; do
      [[ "${entry%% *}" == "$selected" ]] && known=true
    done
    if [[ "$known" == false ]]; then
      echo "no test named $selected" >&2
      exit 1
    fi
  done
  probe_meta
  for entry in "${TESTS[@]}"; do
    name="${entry%% *}"
    function="${entry#* }"
    if [[ $# -eq 0 ]] || grep -qxF "$name" < <(printf '%s\n' "$@"); then
      "$function"
    fi
  done
}

main "$@"
