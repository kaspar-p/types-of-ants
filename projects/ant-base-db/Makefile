PROJECT = ant-base-db
BINARY = ant-db-hand

# The Postgres version in the Dockerfile's FROM line, the image's tag: ant-base-db:18.7.
POSTGRES_VERSION := $(shell sed -n 's|^FROM pgautoupgrade/pgautoupgrade:\([0-9.]*\)-trixie@.*|\1|p' Dockerfile)

# Every database runs on an arm64 host. The hand is built natively in an arm64 Rust container on the
# image's own Debian, needing no emulation, its target in a volume so rebuilds are incremental.
RUST_IMAGE = rust:1-trixie

all: image

# The local image a database's Dockerfile is built FROM, never pushed: `docker save` of the
# database's image carries its layers to the hosts. Each database's `make release` runs this.
image: build/arm64/$(BINARY)
	@test -n "$(POSTGRES_VERSION)" || (echo "No pgautoupgrade/pgautoupgrade:<version>-trixie@<digest> in Dockerfile" >&2; exit 1)
	@docker build --platform linux/arm64 --tag ant-base-db:$(POSTGRES_VERSION) .

build/arm64/$(BINARY):
	@mkdir -p $(@D)
	@docker run --rm --platform linux/arm64 \
		-v "$(abspath ../..)":/src \
		-v "$(HOME)/.cargo/registry":/usr/local/cargo/registry \
		-v ant-base-db-target:/target \
		-w /src \
		$(RUST_IMAGE) \
		sh -c 'cargo build --release -p $(PROJECT) --bin $(BINARY) --target-dir /target && cp /target/release/$(BINARY) /src/projects/$(PROJECT)/$@'

clean:
	rm -rf build

.PHONY: all image clean build/arm64/$(BINARY)
