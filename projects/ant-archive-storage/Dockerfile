ARG TARGET
ARG ARCH

# The x86_64 binary needs glibc 2.39, from Cross.toml's pinned build image: Ubuntu 24.04 has it.
FROM --platform=${TARGET} ubuntu:24.04
WORKDIR /app

ARG ARCH

RUN apt-get -y update; apt-get -y install curl

# The metrics listener is required at startup. Hosts outside the network aren't scraped, so it
# only has to bind, unpublished.
ENV METRICS_PORT=3254

RUN touch .env
COPY build/release/${ARCH}/ant-archive-storage ant-archive-storage

CMD ["./ant-archive-storage"]
