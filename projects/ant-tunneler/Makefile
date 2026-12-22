PROJECT = ant-tunneler

TAILSCALE_VERSION=1.106.6

ifeq ($(HASHICORP_ARCH),)
    $(error HASHICORP_ARCH is not set. Please define it.)
endif

ifeq ($(BUILD_OUTPUT_DIR),)
    $(error BUILD_OUTPUT_DIR is not set. Please define it.)
endif

# Tailscale names its static builds like Hashicorp, e.g. tailscale_1.106.6_arm64.tgz.
TAILSCALE_TARDIR=tailscale_$(TAILSCALE_VERSION)_$(HASHICORP_ARCH)
TAILSCALE_TARFILE=$(TAILSCALE_TARDIR).tgz

# How `file` names each architecture's machine, to check every binary was built for it.
ELF_MACHINE_arm64=ARM aarch64
ELF_MACHINE_amd64=x86-64
ELF_MACHINE_arm=ARM, EABI5
ELF_MACHINE=$(ELF_MACHINE_$(HASHICORP_ARCH))
ifeq ($(ELF_MACHINE),)
    $(error No ELF_MACHINE_$(HASHICORP_ARCH), the machine `file` names for HASHICORP_ARCH)
endif

-include ../../Common.mk

all: release

release: $(BUILD_OUTPUT_DIR)/tailscale $(BUILD_OUTPUT_DIR)/tailscaled
	@echo "built" >> /dev/stderr

clean:
	rm -rf build

build/.cache/:
	@mkdir -p $@

build/.packaging/:
	@mkdir -p $@

build/.cache/$(TAILSCALE_TARFILE): | build/.cache/
# For example: https://pkgs.tailscale.com/stable/tailscale_1.106.6_arm64.tgz
	@cd build/.cache && \
	wget -N https://pkgs.tailscale.com/stable/$(TAILSCALE_TARFILE)

build/.packaging/$(TAILSCALE_TARDIR)/%: build/.cache/$(TAILSCALE_TARFILE) | build/.packaging/
	@tar -xz -f build/.cache/$(TAILSCALE_TARFILE) -C build/.packaging/ $(TAILSCALE_TARDIR)/$*

# A binary for another machine fails on the host with "Exec format error", after the deploy.
$(BUILD_OUTPUT_DIR)/%: build/.packaging/$(TAILSCALE_TARDIR)/% | $(BUILD_OUTPUT_DIR)
	@cp $< $@
	@file -L $@ | grep -q '$(ELF_MACHINE)' || { echo "$@ is not built for $(ELF_MACHINE)" >&2; rm $@; exit 1; }

.PHONY: all clean release
