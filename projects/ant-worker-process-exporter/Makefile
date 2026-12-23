PROJECT = ant-worker-process-exporter

PROCESS_EXPORTER_VERSION=0.8.7

ifeq ($(PROMETHEUS_OS),)
    $(error PROMETHEUS_OS is not set. Please define it.)
endif

ifeq ($(PROMETHEUS_ARCH),)
    $(error PROMETHEUS_ARCH is not set. Please define it.)
endif

ifeq ($(BUILD_OUTPUT_DIR),)
    $(error BUILD_OUTPUT_DIR is not set. Please define it.)
endif

TARDIR=process-exporter-$(PROCESS_EXPORTER_VERSION).$(PROMETHEUS_OS)-$(PROMETHEUS_ARCH)
TARFILE=$(TARDIR).tar.gz

# How `file` names each architecture's machine, to check the binary was built for it.
ELF_MACHINE_arm64=ARM aarch64
ELF_MACHINE_armv7=ARM, EABI5
ELF_MACHINE_amd64=x86-64
ELF_MACHINE=$(ELF_MACHINE_$(PROMETHEUS_ARCH))
ifeq ($(ELF_MACHINE),)
    $(error No ELF_MACHINE_$(PROMETHEUS_ARCH), the machine `file` names for PROMETHEUS_ARCH)
endif

CONFIGS=process-exporter.yaml

-include ../../Common.mk

all: release

release: $(BUILD_OUTPUT_DIR)/process-exporter $(addprefix $(BUILD_OUTPUT_DIR)/,$(CONFIGS))
	@echo "built" >> /dev/stderr

clean:
	rm -rf build

build/.cache/:
	@mkdir -p $@

build/.packaging/:
	@mkdir -p $@

build/.packaging/$(TARDIR)/process-exporter: build/.cache/$(TARFILE) | build/.packaging/
	@tar -xvz -f build/.cache/$(TARFILE) -C build/.packaging/

build/.cache/$(TARFILE): | build/.cache/
	@cd build/.cache && \
	wget -N https://github.com/ncabatoff/process-exporter/releases/download/v$(PROCESS_EXPORTER_VERSION)/$(TARFILE)

# A binary for another machine fails on the host with "Exec format error", after the deploy.
$(BUILD_OUTPUT_DIR)/process-exporter: build/.packaging/$(TARDIR)/process-exporter | $(BUILD_OUTPUT_DIR)
	@cp $< $@
	@file -L $@ | grep -q '$(ELF_MACHINE)' || { echo "$@ is not built for $(ELF_MACHINE)" >&2; rm $@; exit 1; }

$(BUILD_OUTPUT_DIR)/%: % | $(BUILD_OUTPUT_DIR)
	@mkdir -p $(dir $@)
	@cp $< $@

.PHONY: all clean release
