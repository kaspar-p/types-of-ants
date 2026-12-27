ARG TARGET
ARG ARCH

FROM --platform=${TARGET} ubuntu:24.04
WORKDIR /app

ARG ARCH
# The build's version, scripts/docker-publish.sh's tag: build_info reports it, so the dashboards tell
# which build each node outside the network runs.
ARG VERSION

RUN apt-get -y update; apt-get -y install curl

# Its anthill.json's ports: a node outside the network gets no .env from ant-zookeeper. ant-monitor
# scrapes the metrics listener wherever its owner serves it (docs/adding-remote-ant-archive-storage.md).
ENV PRIMARY_PORT=3253
ENV METRICS_PORT=3254
ENV VERSION=${VERSION}

RUN touch .env
COPY build/release/${ARCH}/ant-archive-storage ant-archive-storage

CMD ["./ant-archive-storage"]
