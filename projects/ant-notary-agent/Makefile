PROJECT = ant-notary-agent

SPIRE_VERSION=1.16.0
CONSUL_TEMPLATE_VERSION=0.43.1
SPIFFE_HELPER_VERSION=0.12.4

ifeq ($(HASHICORP_ARCH),)
    $(error HASHICORP_ARCH is not set. Please define it.)
endif

ifeq ($(BUILD_OUTPUT_DIR),)
    $(error BUILD_OUTPUT_DIR is not set. Please define it.)
endif

# SPIRE names its builds like Hashicorp, e.g. spire-1.16.0-linux-arm64-musl.tar.gz. The musl
# builds are static, so the hosts' glibc doesn't matter. One tarball has the server and the agent.
SPIRE_TARFILE=spire-$(SPIRE_VERSION)-linux-$(HASHICORP_ARCH)-musl.tar.gz
CONSUL_TEMPLATE_ZIP=consul-template_$(CONSUL_TEMPLATE_VERSION)_linux_$(HASHICORP_ARCH).zip
# spiffe-helper, which each identity unit ant-host-agent writes runs from this project's directory,
# names amd64 x86_64, e.g. spiffe-helper_v0.12.4_Linux-arm64.tar.gz. Its builds are static too.
SPIFFE_HELPER_ARCH_arm64=arm64
SPIFFE_HELPER_ARCH_amd64=x86_64
SPIFFE_HELPER_TARFILE=spiffe-helper_v$(SPIFFE_HELPER_VERSION)_Linux-$(SPIFFE_HELPER_ARCH_$(HASHICORP_ARCH)).tar.gz
# Per architecture: `ah build` builds them at once, and one shared directory would be overwritten
# by the other architecture's between unpacking and copying.
SPIRE_DIR=build/.packaging/spire_$(HASHICORP_ARCH)
CONSUL_TEMPLATE_DIR=build/.packaging/consul-template_$(HASHICORP_ARCH)
SPIFFE_HELPER_DIR=build/.packaging/spiffe-helper_$(HASHICORP_ARCH)

# How `file` names each architecture's machine, to check every binary was built for it.
ELF_MACHINE_arm64=ARM aarch64
ELF_MACHINE_amd64=x86-64
ELF_MACHINE=$(ELF_MACHINE_$(HASHICORP_ARCH))
ifeq ($(ELF_MACHINE),)
    $(error No ELF_MACHINE_$(HASHICORP_ARCH), the machine `file` names for HASHICORP_ARCH)
endif

-include ../../Common.mk

all: release

release: $(BUILD_OUTPUT_DIR)/spire-agent $(BUILD_OUTPUT_DIR)/consul-template $(BUILD_OUTPUT_DIR)/spiffe-helper $(BUILD_OUTPUT_DIR)/agent.conf.ctmpl
	@echo "built" >> /dev/stderr

clean:
	rm -rf build

build/.cache/:
	@mkdir -p $@

build/.cache/$(SPIRE_TARFILE): | build/.cache/
# For example: https://github.com/spiffe/spire/releases/download/v1.16.0/spire-1.16.0-linux-arm64-musl.tar.gz
	@cd build/.cache && \
	wget -N https://github.com/spiffe/spire/releases/download/v$(SPIRE_VERSION)/$(SPIRE_TARFILE)

$(SPIRE_DIR)/spire-$(SPIRE_VERSION)/bin/spire-agent: build/.cache/$(SPIRE_TARFILE)
	@mkdir -p $(SPIRE_DIR)
	@tar -xz -f $< -C $(SPIRE_DIR) spire-$(SPIRE_VERSION)/bin/spire-agent
	@touch $@

build/.cache/$(CONSUL_TEMPLATE_ZIP): | build/.cache/
	@cd build/.cache && \
	wget -N https://releases.hashicorp.com/consul-template/$(CONSUL_TEMPLATE_VERSION)/$(CONSUL_TEMPLATE_ZIP)

$(CONSUL_TEMPLATE_DIR)/consul-template: build/.cache/$(CONSUL_TEMPLATE_ZIP)
	@mkdir -p $(CONSUL_TEMPLATE_DIR)
	@unzip -o -q $< consul-template -d $(CONSUL_TEMPLATE_DIR)

build/.cache/$(SPIFFE_HELPER_TARFILE): | build/.cache/
# For example: https://github.com/spiffe/spiffe-helper/releases/download/v0.12.4/spiffe-helper_v0.12.4_Linux-arm64.tar.gz
	@cd build/.cache && \
	wget -N https://github.com/spiffe/spiffe-helper/releases/download/v$(SPIFFE_HELPER_VERSION)/$(SPIFFE_HELPER_TARFILE)

$(SPIFFE_HELPER_DIR)/spiffe-helper: build/.cache/$(SPIFFE_HELPER_TARFILE)
	@mkdir -p $(SPIFFE_HELPER_DIR)
	@tar -xz -f $< -C $(SPIFFE_HELPER_DIR) spiffe-helper
	@touch $@

# A binary for another machine fails on the host with "Exec format error", after the deploy.
$(BUILD_OUTPUT_DIR)/spire-agent: $(SPIRE_DIR)/spire-$(SPIRE_VERSION)/bin/spire-agent | $(BUILD_OUTPUT_DIR)
	@cp $< $@
	@file -L $@ | grep -q '$(ELF_MACHINE)' || { echo "$@ is not built for $(ELF_MACHINE)" >&2; rm $@; exit 1; }

$(BUILD_OUTPUT_DIR)/consul-template: $(CONSUL_TEMPLATE_DIR)/consul-template | $(BUILD_OUTPUT_DIR)
	@cp $< $@
	@file -L $@ | grep -q '$(ELF_MACHINE)' || { echo "$@ is not built for $(ELF_MACHINE)" >&2; rm $@; exit 1; }

$(BUILD_OUTPUT_DIR)/spiffe-helper: $(SPIFFE_HELPER_DIR)/spiffe-helper | $(BUILD_OUTPUT_DIR)
	@cp $< $@
	@file -L $@ | grep -q '$(ELF_MACHINE)' || { echo "$@ is not built for $(ELF_MACHINE)" >&2; rm $@; exit 1; }

$(BUILD_OUTPUT_DIR)/%: % | $(BUILD_OUTPUT_DIR)
	@cp $< $@

.PHONY: all clean release
