#!/bin/bash

# Runs every project's alert rule tests (anthill.json observability.alerts, its tests next to it as
# <name>.test.yaml) with promtool, then checks the targets prometheus.yml.ctmpl scrapes.

set -euo pipefail

tests_dir="$(cd "$(dirname "$0")" && pwd)"
monitor_dir="$(cd "$tests_dir/.." && pwd)"
projects_dir="$(cd "$monitor_dir/.." && pwd)"

failed=()
for manifest in "$projects_dir"/*/anthill.json; do
  alerts="$(jq -r '.observability.alerts // empty' "$manifest")"
  tests="$(dirname "$manifest")/${alerts%.yaml}.test.yaml"
  if [[ -z "$alerts" || ! -f "$tests" ]]; then
    continue
  fi
  echo "$(basename "$(dirname "$manifest")"): $alerts" >>/dev/stderr
  promtool test rules "$tests" || failed+=("$(basename "$(dirname "$manifest")")")
done

# The scrape targets, from a throwaway Consul agent holding what prod's does: a service ant-host-agent
# registered, and the storage nodes outside the network as their files in
# ant-archive-storage/external-services register them.
work="$(mktemp -d)"
trap 'rm -rf "$work"' EXIT
consul-template() { "$(git -C "$monitor_dir" rev-parse --show-toplevel)/scripts/consul-template.sh" "$monitor_dir" "$@"; }
free_port() { python3 -c 'import socket; s = socket.socket(); s.bind(("", 0)); print(s.getsockname()[1])'; }
consul_port="$(free_port)"
consul agent -dev -datacenter typesofants -node monitor-test -http-port "$consul_port" \
  -dns-port -1 -grpc-port -1 -grpc-tls-port -1 -serf-lan-port "$(free_port)" -serf-wan-port "$(free_port)" \
  -server-port "$(free_port)" >"$work/consul.log" 2>&1 &
consul_pid=$!
trap 'kill "$consul_pid" 2>/dev/null; rm -rf "$work"' EXIT
export CONSUL_HTTP_ADDR="127.0.0.1:$consul_port"
until consul members >/dev/null 2>&1; do sleep 0.2; done
until consul catalog nodes >/dev/null 2>&1; do sleep 0.2; done

# A storage node with an identity, its metrics on a port of their own over mutual TLS, and an
# exporter without one.
consul services register -name ant-archive-storage -tag typesofants:service -port 3253 \
  -meta role=prod -meta scheme=https -meta metrics_port=3254 -meta metrics_scheme=https >/dev/null
consul services register -name ant-worker-node-metrics-exporter -tag typesofants:service \
  -port 3249 -meta role=infra -meta metrics_port=3249 >/dev/null
# The host's ant-host-agent, whose certificate is the host's own.
consul services register -name ant-host-agent -tag typesofants:service -port 3232 \
  -meta role=infra -meta scheme=https -meta metrics_port=3263 -meta metrics_scheme=https >/dev/null
consul services register -name ant-data-farm -tag typesofants:service -port 3236 \
  -meta role=prod -meta archetype=postgres >/dev/null
consul services register -name ant-just-checking-in -tag typesofants:service -port 3250 \
  -meta role=prod >/dev/null
# One ant-matchmaker serving its API over mutual TLS, metrics included, and one from before.
consul services register -name ant-matchmaker -id ant-matchmaker-mtls -tag typesofants:service \
  -port 3245 -meta role=infra -meta metrics_port=3245 -meta metrics_path=/v1/agent/metrics \
  -meta metrics_scheme=https >/dev/null
consul services register -name ant-matchmaker -id ant-matchmaker-http -tag typesofants:service \
  -port 13245 -meta role=infra -meta metrics_port=13245 -meta metrics_path=/v1/agent/metrics \
  >/dev/null
# Services whose metrics are on their mutual TLS port, as ant-host-agent registers them.
consul services register -name ant-sawmill -tag typesofants:service -port 3270 \
  -meta role=prod -meta scheme=https -meta metrics_port=3270 -meta metrics_scheme=https >/dev/null
consul services register -name ant-siren -tag typesofants:service -port 3272 \
  -meta role=prod -meta scheme=https -meta metrics_port=3272 -meta metrics_scheme=https >/dev/null
for registration in "$projects_dir"/ant-archive-storage/external-services/*.json; do
  curl -sf -X PUT --data @"$registration" "http://$CONSUL_HTTP_ADDR/v1/catalog/register" >/dev/null
done

# Each project's scrape jobs (anthill.json observability.metrics_scrape_jobs), where ant-zookeeper's
# prod deploy of it puts them: under its role, infra for global infrastructure.
for manifest in "$projects_dir"/*/anthill.json; do
  metrics_scrape_jobs="$(jq -r '.observability.metrics_scrape_jobs // empty' "$manifest")"
  [[ -n "$metrics_scrape_jobs" ]] || continue
  project="$(jq -r .project "$manifest")"
  role="$(jq -r 'if .cluster == "global_infrastructure" then "infra" else "prod" end' "$manifest")"
  consul kv put "typesofants/observability/metrics_scrape_jobs/$role/$project" \
    @"$(dirname "$manifest")/$metrics_scrape_jobs" >/dev/null
done

ANT_MATCHMAKER_HTTP_PORT="$consul_port" PERSIST_DIR="$work" consul-template -once \
  -consul-addr "$CONSUL_HTTP_ADDR" \
  -template "$monitor_dir/prometheus.yml.ctmpl:$work/prometheus.yml" >>/dev/stderr

# Prometheus loads the config with ant-monitor's certificate, as ant-host-agent starts it, and
# without one, as `ah dev` does.
echo "ant-monitor: prometheus.yml.ctmpl with and without a certificate" >>/dev/stderr
mkdir "$work/tls" "$work/with-tls"
openssl req -x509 -newkey ec -pkeyopt ec_paramgen_curve:P-256 -nodes -days 1 \
  -subj /CN=service.ant-monitor.infra -keyout "$work/tls/key.pem" -out "$work/tls/cert.pem" 2>/dev/null
cp "$work/tls/cert.pem" "$work/tls/roots.pem"
ANT_MATCHMAKER_HTTP_PORT="$consul_port" PERSIST_DIR="$work" TYPESOFANTS_TLS_DIR="$work/tls" \
  consul-template -once -consul-addr "$CONSUL_HTTP_ADDR" \
  -template "$monitor_dir/prometheus.yml.ctmpl:$work/with-tls/prometheus.yml" >>/dev/stderr
promtool check config --syntax-only "$work/prometheus.yml" >/dev/null || failed+=("ant-monitor (config)")
promtool check config --syntax-only "$work/with-tls/prometheus.yml" >/dev/null ||
  failed+=("ant-monitor (config with a certificate)")
if ! grep -q "cert_file: $work/tls/cert.pem" "$work/with-tls/prometheus.yml"; then
  echo "prometheus.yml with a certificate presents none" >>/dev/stderr
  failed+=("ant-monitor (config with a certificate)")
fi
# Every program serving mutual TLS is asked for its own name: each Consul agent, each project's
# metrics, each host's ant-host-agent, ant-siren for alerts, and each exporter a project's own
# scrape jobs ask, in the role its key in Consul names.
probes="$(grep -c 'job_name:' "$projects_dir/ant-just-checking-in/metrics-scrape-jobs.yaml")"
if ! diff <(grep -o 'server_name: .*' "$work/with-tls/prometheus.yml" | sort) <(printf 'server_name: %s\n' \
  machine.monitor-test service.ant-archive-storage.prod service.ant-matchmaker.infra \
  service.ant-measuring-the-database.infra service.ant-sawmill.prod service.ant-siren.prod \
  service.ant-siren.prod $(printf 'service.ant-just-checking-in.prod %.0s' $(seq "$probes")) | sort) \
  >>/dev/stderr; then
  failed+=("ant-monitor (names with a certificate)")
fi

# The alerts every registered service has for being what it is, rendered from the same agent.
echo "ant-monitor: alerts.yaml.ctmpl built-in alerts" >>/dev/stderr
mkdir "$work/alerts"
consul-template -once -consul-addr "$CONSUL_HTTP_ADDR" \
  -template "$monitor_dir/alerts.yaml.ctmpl:$work/alerts/alerts.yaml" >>/dev/stderr
cp "$tests_dir/built-in-alerts.test.yaml" "$work/alerts/"
promtool test rules "$work/alerts/built-in-alerts.test.yaml" || failed+=("ant-monitor (built-in alerts)")
# A database answers no HTTP, and the storage nodes outside the fleet aren't ours to alert on.
if ! diff <(grep -o 'alert: .*' "$work/alerts/alerts.yaml" | sort) <(printf 'alert: %s\n' \
  ant-archive-storage.http.errors ant-archive-storage.log.errors ant-data-farm.log.errors \
  ant-host-agent.http.errors ant-host-agent.log.errors ant-just-checking-in.http.errors \
  ant-just-checking-in.log.errors ant-matchmaker.http.errors ant-matchmaker.log.errors \
  ant-sawmill.http.errors ant-sawmill.log.errors ant-siren.http.errors ant-siren.log.errors \
  ant-worker-node-metrics-exporter.http.errors ant-worker-node-metrics-exporter.log.errors) \
  >>/dev/stderr; then
  failed+=("ant-monitor (built-in alerts' names)")
fi

# Each target as Prometheus would scrape it, sorted: its URL, the target a /probe is asked about,
# and the labels it adds. Relabeling drops a target by leaving it no labels.
targets() {
  promtool check service-discovery --timeout 5s "$work/prometheus.yml" "$1" |
    jq -S '[.[] | .labels | select(length > 0) | {
      url: "\(.__scheme__)://\(.__address__)\(.__metrics_path__)",
      job, instance, role
    } + if .__param_target then {probe: .__param_target} else {} end] | sort_by(.instance, .url)'
}

# Expects job $1's targets to be $2.
expect_targets() {
  echo "ant-monitor: prometheus.yml.ctmpl $1" >>/dev/stderr
  if ! diff <(targets "$1") <(jq -S . <<<"$2") >>/dev/stderr; then
    failed+=("ant-monitor ($1)")
  fi
}

expect_targets "services" '[
  {"url": "http://127.0.0.1:3249/metrics", "job": "ant-worker-node-metrics-exporter", "instance": "monitor-test", "role": "infra"}
]'
# Each Consul agent, over mutual TLS once its API is.
expect_targets "ant-matchmaker" '[
  {"url": "http://127.0.0.1:13245/v1/agent/metrics", "job": "ant-matchmaker", "instance": "monitor-test", "role": "infra"},
  {"url": "https://127.0.0.1:3245/v1/agent/metrics", "job": "ant-matchmaker", "instance": "monitor-test", "role": "infra"}
]'
# Each project serving its metrics over mutual TLS, a job for each role, requiring its name.
expect_targets "services ant-archive-storage prod" '[
  {"url": "https://127.0.0.1:3254/metrics", "job": "ant-archive-storage", "instance": "monitor-test", "role": "prod"}
]'
# Each host's ant-host-agent, a job for each, requiring the host's name.
expect_targets "services ant-host-agent monitor-test" '[
  {"url": "https://127.0.0.1:3263/metrics", "job": "ant-host-agent", "instance": "monitor-test", "role": "infra"}
]'
expect_targets "services ant-sawmill prod" '[
  {"url": "https://127.0.0.1:3270/metrics", "job": "ant-sawmill", "instance": "monitor-test", "role": "prod"}
]'
expect_targets "services ant-siren prod" '[
  {"url": "https://127.0.0.1:3272/metrics", "job": "ant-siren", "instance": "monitor-test", "role": "prod"}
]'
expect_targets "ant-measuring-the-database postgres" '[
  {"url": "https://127.0.0.1:3244/probe", "job": "ant-data-farm", "instance": "monitor-test", "role": "prod", "probe": "postgres://127.0.0.1:3236/typesofants"}
]'
expect_targets "external services" '[
  {"url": "https://ext-ant-archive-storage.alexycn.ca:3254/metrics", "job": "ant-archive-storage", "instance": "alex01", "role": "prod"},
  {"url": "https://prometheus.ant-archive-storage.hisbaan.com:443/metrics", "job": "ant-archive-storage", "instance": "hisbaan01", "role": "prod"}
]'
# Cloudflare's own page, which its edge answers without asking any origin: next to the sites' probes,
# it tells a slow edge from a slow trip to the origin.
expect_targets "ant-just-checking-in www.typesofants.org/cdn-cgi/trace" '[
  {"url": "https://127.0.0.1:3250/probe", "job": "ant-just-checking-in", "instance": "https://www.typesofants.org/cdn-cgi/trace", "role": null, "probe": "https://www.typesofants.org/cdn-cgi/trace"}
]'
expect_targets "ant-just-checking-in ipv6 www.typesofants.org/cdn-cgi/trace" '[
  {"url": "https://127.0.0.1:3250/probe", "job": "ant-just-checking-in", "instance": "https://www.typesofants.org/cdn-cgi/trace", "role": null, "probe": "https://www.typesofants.org/cdn-cgi/trace"}
]'

if ((${#failed[@]})); then
  echo "failed: ${failed[*]}" >>/dev/stderr
  exit 1
fi
