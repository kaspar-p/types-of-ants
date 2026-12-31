PROJECT = ant-base-db
BINARY = ant-db-hand

# The Postgres version in the Dockerfile's FROM line, the image's tag: ant-base-db:18.7.
POSTGRES_VERSION := $(shell sed -n 's|^FROM pgautoupgrade/pgautoupgrade:\([0-9.]*\)-trixie@.*|\1|p' Dockerfile)

# Every database runs on an arm64 host. The hand is built like every Rust binary the hosts run,
# with cross, against a glibc older than the image's, so it runs there.
HAND_TARGET = aarch64-unknown-linux-gnu

all: image

# The local image a database's Dockerfile is built FROM, never pushed: `docker save` of the
# database's image carries its layers to the hosts. Each database's `make release` runs this.
image:
	@test -n "$(POSTGRES_VERSION)" || (echo "No pgautoupgrade/pgautoupgrade:<version>-trixie@<digest> in Dockerfile" >&2; exit 1)
	@docker build --platform linux/arm64 --tag ant-base-db:$(POSTGRES_VERSION) .

# The hand, into HAND_OUTPUT_DIR: a database's installation ships it beside its docker-compose.yml,
# and its hand container runs it from there, so a new hand leaves the database's image alone.
hand:
	@test -n "$(HAND_OUTPUT_DIR)" || (echo "HAND_OUTPUT_DIR is not set" >&2; exit 1)
	@cross build --release --target=$(HAND_TARGET) -p $(PROJECT) --bin $(BINARY)
	@mkdir -p "$(HAND_OUTPUT_DIR)"
	@cp ../../target/$(HAND_TARGET)/release/$(BINARY) "$(HAND_OUTPUT_DIR)/$(BINARY)"

clean:
	rm -rf build

.PHONY: all image hand clean
