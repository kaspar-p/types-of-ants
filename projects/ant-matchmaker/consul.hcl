datacenter = "typesofants"
log_level  = "INFO"
bind_addr  = "{{ GetPrivateIP }}"
# The HTTP API on the LAN too, so Prometheus on another host can scrape the agent's metrics. Without
# ACLs, anything on the LAN can then also change the catalog.
client_addr = "127.0.0.1 {{ GetPrivateIP }}"

leave_on_terminate = true
rejoin_after_leave = true
server_rejoin_age_max = "1440h"

ports {
  dns      = -1
  serf_wan = -1
  grpc     = -1
  grpc_tls = -1
}

telemetry {
  prometheus_retention_time = "60s"
}

performance {
  raft_multiplier = 1
}
