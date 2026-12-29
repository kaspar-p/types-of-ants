#!/bin/bash

set -euo pipefail

function _get_log_prefix() {
  local dt
  dt="$(date -Iseconds)"
  echo "INFO [ $dt ]"
}

function log() {
  echo "$(_get_log_prefix)" "$@" | tee -a "$(git rev-parse --show-toplevel)/scripts/scripts.log" >> /dev/stderr
}

function usage() {
  echo "USAGE: $0 <project-name> <deploy-environment> <host>
    project-name: 'ant-gateway', 'ant-data-farm', ...
    deploy-environment: 'beta', 'prod', 'dev'
    host: 000, 001, antworker002, ...
" >> /dev/stderr

  exit 1
}

function run_command() {
  "$@" > >(sed "s/^/$(_get_log_prefix)   /") | tee -a "$(git rev-parse --show-toplevel)/scripts/scripts.log" >> /dev/stderr
}

function project_version() {
  local commit_sha
  commit_sha="$(git log --format='%h' -n 1)"
  
  local commit_datetime
  commit_datetime="$(git show -s --date=format:'%Y-%m-%d-%H-%M' --format=%cd "${commit_sha}")"
  
  local commit_number
  commit_number="$(git rev-list --count HEAD)"
  
  local install_version="${commit_number}-${commit_datetime}-${commit_sha}"

  echo "$install_version"
}

function get_services() {
  local repository_root
  repository_root="$(git rev-parse --show-toplevel)"

  cat "$repository_root/services.json"
}

function find_host_project_pairs_with_env() {
  local env="$1"

  get_services | jq -rc "
    .hosts |
    to_entries | 
    map(
      select(.value.services | map(select(.env == \"$env\")) | length > 0) | 
      { host: .key, project: .value.services[] | .service }
    )[]"
}

function find_hosts_with_agent_env() {
  local env="$1"

  get_services | jq -rc "
    .hosts |
    to_entries | 
    map(
      select(.value.services | map(select(
        .env == \"$env\" and .service == \"ant-host-agent\"
      )) | length > 0) | .key
    )[]"
}

function find_projects_in_env() {
  local env="$1"

  get_services | jq -rc "
    .hosts |
    to_entries[] |
    .value.services[] |
    select(.env == \"$env\").service" | sort | uniq
}

function get_project_config() {
  local project="$1"

  local repository_root
  repository_root="$(git rev-parse --show-toplevel)"

  cat "$repository_root/projects/$project/anthill.json"
}

function get_build() {
  local project="$1"
  get_project_config "$project" | jq -r '.build'
}

function get_project_secrets() {
  local project="$1"
  get_project_config "$project" | jq -rc '.secrets'
}

function is_project_docker() {
  local project="$1"
  test "$(get_build "$project")" == "docker"
}

# Print a secret's value: dev's from secrets/dev, the others decrypted from ant-zookeeper's
# secrets-db by `ah tool secret read`.
function read_secret() {
  local deploy_env="$1"
  local name="$2"

  if [[ $deploy_env == "dev" ]]; then
    cat "$repository_root/secrets/dev/$name.secret"
  else
    ah tool secret read "$deploy_env" "$name"
  fi
}

# Print "<address> <port>" of the one instance of a service in the environment's role, from Consul:
# dev's own agent for dev, and for the others a server's API over mutual TLS as the person at the
# laptop, user.<$USER>, the first that answers of the servers in prod's join list, from a random
# one, as `ah curl` finds them (anthill's Consul). The catalog holds every role's instances, so an
# unfiltered first one may be prod's.
function consul_service_address() {
  local deploy_env="$1"
  local service="$2"

  local query=(--silent --fail --max-time 5 --get --data-urlencode "filter=ServiceMeta.role == \"$deploy_env\"")
  local instances
  if [[ $deploy_env == "dev" ]]; then
    local consul_port
    consul_port="$(
      # shellcheck disable=SC1091
      source "$repository_root/secrets/dev/build.cfg"
      echo "$ANT_MATCHMAKER_HTTP_PORT"
    )"
    instances="$(curl "${query[@]}" "http://localhost:$consul_port/v1/catalog/service/$service")" || {
      echo "No answer from Consul on $consul_port: is \`ah dev ant-matchmaker\` running?" >> /dev/stderr
      return 1
    }
  else
    local identity="$repository_root/secrets/dev/tls/user.$USER"
    if [[ ! -f $identity/cert.pem ]]; then
      echo "No certificate in $identity: run \`ah tool notary mint-laptop\`" >> /dev/stderr
      return 1
    fi
    local port servers
    read -r port servers <<< "$(
      # shellcheck disable=SC1091
      source "$repository_root/projects/ant-zookeeper/dev-fs/dev-fs/envs/prod.build.cfg"
      echo "$ANT_MATCHMAKER_HTTP_PORT $(sed -E 's/-retry-join //g; s/:[0-9]+//g' <<< "$ANT_MATCHMAKER_RETRY_JOIN_FLAGS")"
    )"
    local hosts
    read -r -a hosts <<< "$servers"
    local name=service.ant-matchmaker.infra
    local first=$((RANDOM % ${#hosts[@]})) i
    for ((i = 0; i < ${#hosts[@]}; i++)); do
      local host="${hosts[$(((first + i) % ${#hosts[@]}))]}"
      instances="$(curl "${query[@]}" --connect-to "$name:$port:$host:$port" \
        --cert "$identity/cert.pem" --key "$identity/key.pem" --cacert "$identity/roots.pem" \
        "https://$name:$port/v1/catalog/service/$service")" && break
      instances=""
    done
    if [[ -z $instances ]]; then
      echo "No Consul server answered of ${hosts[*]}, as $(basename "$identity")" >> /dev/stderr
      return 1
    fi
  fi

  local count
  count="$(jq 'length' <<< "$instances")"
  if [[ $count != 1 ]]; then
    echo "$count instances of $service in $deploy_env, not one" >> /dev/stderr
    return 1
  fi
  jq -r '.[0] | "\(if .ServiceAddress == "" then .Address else .ServiceAddress end) \(.ServicePort)"' <<< "$instances"
}

# Export libpq's variables for psql to log in to <project>'s database in <deploy_env> as its owner,
# postgres, in the database every one is, typesofants (ant_library::db's OWNER and DATABASE), its
# one instance as Consul has it: without a password in dev, whose databases have no identity and
# let every login in; elsewhere over TLS as ant-zookeeper's identity on this laptop, acting as the
# owner, as its migrations do, since a database logs a TCP client in by its certificate alone
# (projects/ant-base-db/pg_hba.conf). `ah tool notary mint-laptop` writes the identity where
# ant-zookeeper keeps it, under its root (anthill's zookeeper_root, ant-zookeeper's laptop_files).
function export_database_login() {
  local deploy_env="$1"
  local project="$2"

  local address ip port
  address="$(consul_service_address "$deploy_env" "$project")"
  read -r ip port <<< "$address"
  export PGPORT="$port" PGDATABASE=typesofants

  if [[ $deploy_env == "dev" ]]; then
    export PGHOST="$ip" PGUSER=postgres
    return
  fi

  local zookeeper=service.ant-zookeeper.infra
  local identity="$repository_root/projects/ant-zookeeper/dev-fs/dev-fs/secrets/dev/tls/$zookeeper"
  export PGHOST="service.$project.$deploy_env" PGHOSTADDR="$ip" PGUSER="$zookeeper" \
    PGOPTIONS="-c role=postgres" PGSSLMODE=verify-full PGSSLCERT="$identity/cert.pem" \
    PGSSLKEY="$identity/key.pem" PGSSLROOTCERT="$identity/roots.pem"
}

# Refuse a psql older than the pg_dump that wrote the dump: a newer pg_dump writes meta-commands an
# older psql doesn't know, like 18.7's \restrict, which psql 17.5 skips with an error.
function check_psql_reads_dump() {
  local dump="$1"

  local dumped_by
  dumped_by="$(grep -m1 -o 'Dumped by pg_dump version [0-9][0-9.]*' "$dump" | awk '{print $NF}' || true)"
  if [[ -z $dumped_by ]]; then
    echo "$dump names no pg_dump version: not a dump?" >> /dev/stderr
    return 1
  fi

  local psql_version
  psql_version="$(psql --version | awk '{print $3}')"
  if [[ "$(printf '%s\n%s\n' "$dumped_by" "$psql_version" | sort -V | head -1)" != "$dumped_by" ]]; then
    echo "psql $psql_version ($(command -v psql)) is older than pg_dump $dumped_by, which wrote $dump: put a psql of at least $dumped_by first on PATH" >> /dev/stderr
    return 1
  fi
}

function deploy_env_filepath() {
   local deploy_env="$1"

  if [[ $deploy_env == "dev" ]]; then
    echo "$repository_root/secrets/dev/build.cfg"
  else
    echo "$repository_root/projects/ant-zookeeper/dev-fs/dev-fs/envs/$deploy_env.build.cfg"
  fi
}

function get_docker_platform() {
  local host="$1"
  local arch
  arch="$(get_architecture "$host")"
  local rust_target
  rust_target="$(get_services | jq -r ".architectures[\"$arch\"].docker_platform")"

  echo "$rust_target"
}

function get_architecture() {
  local host="$1"
  
  local arch
  arch="$(get_services | jq -r ".hosts[\"$host\"].architecture")"
  
  echo "$arch"
}

function get_all_architectures() {
  get_services | jq -r '.architectures | keys | join(" ")'
}

function get_prometheus_os() {
  local arch="$1"

  local rust_target
  prometheus_os="$(get_services | jq -r ".architectures[\"$arch\"].prometheus_os")"

  echo "$prometheus_os"
}

function get_prometheus_arch() {
  local arch="$1"

  local rust_target
  prometheus_arch="$(get_services | jq -r ".architectures[\"$arch\"].prometheus_arch")"

  echo "$prometheus_arch"
}

function get_docker_platform_arch() {
  local host="$1"
  local arch
  arch="$(get_architecture "$host")"

  local rust_target
  rust_target="$(get_services | jq -r ".architectures[\"$arch\"].docker_platform" | cut -d '/' -f 2)"

  echo "$rust_target"
}

function register_artifact() {
  local project="$1"
  local version="$2"
  local arch="$3"
  local path="$4"

  curl \
    --no-progress-meter \
    -X POST \
    --fail-with-body \
    -w "\n" \
    -H "X-Ant-Project: $project" \
    -H "X-Ant-Version: $version" \
    -H "X-Ant-Architecture: $arch" \
    -F file="@$path" \
    localhost:3235/service/artifact
}

function get_rust_target() {
  local arch="$1"

  local rust_target
  rust_target="$(get_services | jq -r ".architectures[\"$arch\"].rust_target")"

  echo "$rust_target"
}

function smoke_test_systemd() {
  local project="$1"
  run_command sudo systemctl status "$project.service"
}
