PROJECT = ant-switchboard

HEADSCALE_VERSION=0.29.9

ifeq ($(HASHICORP_ARCH),)
    $(error HASHICORP_ARCH is not set. Please define it.)
endif

ifeq ($(BUILD_OUTPUT_DIR),)
    $(error BUILD_OUTPUT_DIR is not set. Please define it.)
endif

# headscale names its builds like Hashicorp, e.g. headscale_0.29.9_linux_arm64.
HEADSCALE_FILE=headscale_$(HEADSCALE_VERSION)_linux_$(HASHICORP_ARCH)

# One for this machine too, to check the policy with headscale's own check before it ships.
BUILD_OS=$(shell uname -s | tr '[:upper:]' '[:lower:]')
BUILD_ARCH_x86_64=amd64
BUILD_ARCH_arm64=arm64
BUILD_ARCH_aarch64=arm64
BUILD_ARCH=$(BUILD_ARCH_$(shell uname -m))
CHECK_HEADSCALE_FILE=headscale_$(HEADSCALE_VERSION)_$(BUILD_OS)_$(BUILD_ARCH)

# How `file` names each architecture's machine, to check the binary was built for it.
ELF_MACHINE_arm64=ARM aarch64
ELF_MACHINE_amd64=x86-64
ELF_MACHINE=$(ELF_MACHINE_$(HASHICORP_ARCH))
ifeq ($(ELF_MACHINE),)
    $(error No ELF_MACHINE_$(HASHICORP_ARCH), the machine `file` names for HASHICORP_ARCH)
endif

-include ../../Common.mk

all: release

release: $(BUILD_OUTPUT_DIR)/headscale $(BUILD_OUTPUT_DIR)/config.yaml $(BUILD_OUTPUT_DIR)/policy.json $(BUILD_OUTPUT_DIR)/api-key.sh
	@echo "built" >> /dev/stderr

clean:
	rm -rf build

build/.cache/:
	@mkdir -p $@

$(addprefix build/.cache/,$(HEADSCALE_FILE) $(CHECK_HEADSCALE_FILE)): build/.cache/%: | build/.cache/
# For example: https://github.com/juanfont/headscale/releases/download/v0.29.9/headscale_0.29.9_linux_arm64
	@cd build/.cache && \
	wget -N https://github.com/juanfont/headscale/releases/download/v$(HEADSCALE_VERSION)/$*
	@chmod +x $@

# A binary for another machine fails on the host with "Exec format error", after the deploy.
$(BUILD_OUTPUT_DIR)/headscale: build/.cache/$(HEADSCALE_FILE) | $(BUILD_OUTPUT_DIR)
	@cp $< $@
	@file -L $@ | grep -q '$(ELF_MACHINE)' || { echo "$@ is not built for $(ELF_MACHINE)" >&2; rm $@; exit 1; }

$(BUILD_OUTPUT_DIR)/policy.json: policy.json build/.cache/$(CHECK_HEADSCALE_FILE) | $(BUILD_OUTPUT_DIR)
	@scripts/check-policy.sh build/.cache/$(CHECK_HEADSCALE_FILE) policy.json
	@cp $< $@

$(BUILD_OUTPUT_DIR)/%: % | $(BUILD_OUTPUT_DIR)
	@cp $< $@

# The headscale for this machine, for tests that run scripts/throwaway-headscale.sh.
check-headscale: build/.cache/$(CHECK_HEADSCALE_FILE)
	@echo $(CURDIR)/$<

.PHONY: all clean release check-headscale
