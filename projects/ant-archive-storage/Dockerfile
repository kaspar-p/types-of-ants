ARG TARGET
ARG ARCH

FROM --platform=${TARGET} ubuntu:24.10
WORKDIR /app

ARG ARCH
# The build's version, scripts/docker-publish.sh's tag: build_info reports it, so the dashboards tell
# which build each node outside the network runs.
ARG VERSION

RUN apt-get -y update; apt-get -y install curl

# The metrics listener is required at startup. ant-monitor scrapes it on nodes outside the network
# wherever their owner serves it (docs/adding-remote-ant-archive-storage.md).
ENV METRICS_PORT=3254
ENV VERSION=${VERSION}

RUN touch .env
COPY build/release/${ARCH}/ant-archive-storage ant-archive-storage

CMD ["./ant-archive-storage"]
