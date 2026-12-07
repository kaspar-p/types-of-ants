PROJECT = ant-lumberjack

VECTOR_VERSION=0.62.0
CONSUL_TEMPLATE_VERSION=0.43.1

ifeq ($(RUST_TARGET),)
    $(error RUST_TARGET is not set. Please define it.)
endif

ifeq ($(HASHICORP_ARCH),)
    $(error HASHICORP_ARCH is not set. Please define it.)
endif

ifeq ($(BUILD_OUTPUT_DIR),)
    $(error BUILD_OUTPUT_DIR is not set. Please define it.)
endif

# Vector names its builds after the Rust target, e.g. aarch64-unknown-linux-gnu.
VECTOR_TARDIR=vector-$(RUST_TARGET)
VECTOR_TARFILE=vector-$(VECTOR_VERSION)-$(RUST_TARGET).tar.gz
CONSUL_TEMPLATE_ZIP=consul-template_$(CONSUL_TEMPLATE_VERSION)_linux_$(HASHICORP_ARCH).zip
# Per architecture: `ah build` builds them at once, and one shared file was overwritten by the other
# architecture's between unzipping and copying it.
CONSUL_TEMPLATE_DIR=build/.packaging/consul-template_$(HASHICORP_ARCH)

# How `file` names each architecture's machine, to check every binary was built for it.
ELF_MACHINE_arm64=ARM aarch64
ELF_MACHINE_amd64=x86-64
ELF_MACHINE=$(ELF_MACHINE_$(HASHICORP_ARCH))
ifeq ($(ELF_MACHINE),)
    $(error No ELF_MACHINE_$(HASHICORP_ARCH), the machine `file` names for HASHICORP_ARCH)
endif

CONFIGS=vector.yaml.ctmpl journald.yaml docker.yaml sink.yaml.ctmpl roles.yaml.ctmpl log-metrics.yaml.ctmpl

-include ../../Common.mk

all: release

release: $(BUILD_OUTPUT_DIR)/vector $(BUILD_OUTPUT_DIR)/consul-template $(addprefix $(BUILD_OUTPUT_DIR)/,$(CONFIGS))
	@echo "built" >> /dev/stderr

clean:
	rm -rf build

build/.cache/:
	@mkdir -p $@

build/.packaging/:
	@mkdir -p $@

build/.cache/$(VECTOR_TARFILE): | build/.cache/
# For example: https://github.com/vectordotdev/vector/releases/download/v0.62.0/vector-0.62.0-aarch64-unknown-linux-gnu.tar.gz
	@cd build/.cache && \
	wget -N https://github.com/vectordotdev/vector/releases/download/v$(VECTOR_VERSION)/$(VECTOR_TARFILE)

build/.packaging/$(VECTOR_TARDIR)/bin/vector: build/.cache/$(VECTOR_TARFILE) | build/.packaging/
	@tar -xvz -f build/.cache/$(VECTOR_TARFILE) -C build/.packaging/

build/.cache/$(CONSUL_TEMPLATE_ZIP): | build/.cache/
	@cd build/.cache && \
	wget -N https://releases.hashicorp.com/consul-template/$(CONSUL_TEMPLATE_VERSION)/$(CONSUL_TEMPLATE_ZIP)

$(CONSUL_TEMPLATE_DIR)/consul-template: build/.cache/$(CONSUL_TEMPLATE_ZIP) | build/.packaging/
	@unzip -o -q build/.cache/$(CONSUL_TEMPLATE_ZIP) consul-template -d $(CONSUL_TEMPLATE_DIR)

# A binary for another machine fails on the host with "Exec format error", after the deploy.
$(BUILD_OUTPUT_DIR)/vector: build/.packaging/$(VECTOR_TARDIR)/bin/vector | $(BUILD_OUTPUT_DIR)
	@cp $< $@
	@file -L $@ | grep -q '$(ELF_MACHINE)' || { echo "$@ is not built for $(ELF_MACHINE)" >&2; rm $@; exit 1; }

$(BUILD_OUTPUT_DIR)/consul-template: $(CONSUL_TEMPLATE_DIR)/consul-template | $(BUILD_OUTPUT_DIR)
	@cp $< $@
	@file -L $@ | grep -q '$(ELF_MACHINE)' || { echo "$@ is not built for $(ELF_MACHINE)" >&2; rm $@; exit 1; }

$(BUILD_OUTPUT_DIR)/%: % | $(BUILD_OUTPUT_DIR)
	@mkdir -p $(dir $@)
	@cp $< $@

.PHONY: all clean release
