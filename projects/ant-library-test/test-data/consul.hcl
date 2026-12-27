datacenter = "typesofants"
log_level  = "INFO"
# Where a service registered without an address is reached, as ant-host-agent registers them: test
# servers, like TestDatabase's, listen on localhost.
bind_addr  = "127.0.0.1"

leave_on_terminate = true
rejoin_after_leave = true

encrypt = "DH3SvNpT/0lleg3qsV9Zu5+HUdLRiJCIguC8WRtE5n4="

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
