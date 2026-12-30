# ant-bouncer

An inbound-traffic proxy for programs that don't support mTLS. Not deployable by
itself, uses the identity of the main service (e.g. `ant-monitor-fe` since
Grafana has no inbound mTLS support).

It serves at the `ports.bouncer` port of the main service and the main service
then receives at `ports.primary`, and binds only to localhost. The Consul
registration lists the `port.bouncer` as the main accessible port.

Not to be meant for outbound traffic, but perfect for:

- metrics exporters,
- Grafana,
- or other programs that don't typically support being mTLS servers.

## Usage

Just declare a free `ports.bouncer` port, `ant-host-agent` and `ant-zookeeper`
do the rest.
