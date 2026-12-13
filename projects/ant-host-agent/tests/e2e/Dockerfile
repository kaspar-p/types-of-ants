# A host as the agent sees it: the hosts' Ubuntu release and systemd, booted as PID 1.
FROM ubuntu:22.04

RUN apt-get update \
  && DEBIAN_FRONTEND=noninteractive apt-get install -y --no-install-recommends \
    systemd systemd-sysv dbus ca-certificates \
  && rm -rf /var/lib/apt/lists/*

RUN mkdir -p /home/ant/service /home/ant/persist /etc/credstore/typesofants

# systemd shuts down on SIGRTMIN+3, not docker's SIGTERM.
STOPSIGNAL SIGRTMIN+3
CMD ["/sbin/init"]
