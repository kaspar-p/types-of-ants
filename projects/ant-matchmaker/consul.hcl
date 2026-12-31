datacenter = "typesofants"
log_level  = "INFO"
bind_addr  = "{{ GetPrivateIP }}"
# Plain HTTP for the host's own services only. Other hosts and the laptop call the API over mutual
# TLS on the private address, see .anthill/run.sh.
client_addr = "127.0.0.1"

# A restart, like a deploy's, doesn't take the host's services out of the catalog: the host is
# failed until it's back, and every other host's discovery keeps them. Only ant-host-agent
# removes a service, by deregistering it. Clients would leave by default.
leave_on_terminate = false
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
