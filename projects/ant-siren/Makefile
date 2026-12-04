PROJECT = ant-siren

ALERTMANAGER_VERSION=0.35.1

ifeq ($(PROMETHEUS_OS),)
    $(error PROMETHEUS_OS is not set. Please define it.)
endif

ifeq ($(PROMETHEUS_ARCH),)
    $(error PROMETHEUS_ARCH is not set. Please define it.)
endif

ifeq ($(BUILD_OUTPUT_DIR),)
    $(error BUILD_OUTPUT_DIR is not set. Please define it.)
endif

TARDIR=alertmanager-$(ALERTMANAGER_VERSION).$(PROMETHEUS_OS)-$(PROMETHEUS_ARCH)
TARFILE=$(TARDIR).tar.gz

-include ../../Common.mk

all: release

release: $(BUILD_OUTPUT_DIR)/alertmanager $(BUILD_OUTPUT_DIR)/alertmanager.yml
	@echo "built" >> /dev/stderr

clean:
	rm -rf build

build/.cache/:
	@mkdir -p $@

build/.packaging/:
	@mkdir -p $@

build/.cache/$(TARFILE): | build/.cache/
# For example: https://github.com/prometheus/alertmanager/releases/download/v0.35.1/alertmanager-0.35.1.linux-arm64.tar.gz
	@cd build/.cache && \
	wget -N https://github.com/prometheus/alertmanager/releases/download/v$(ALERTMANAGER_VERSION)/$(TARFILE)

build/.packaging/$(TARDIR)/alertmanager: build/.cache/$(TARFILE) | build/.packaging/
	@tar -xz -f build/.cache/$(TARFILE) -C build/.packaging/

$(BUILD_OUTPUT_DIR)/alertmanager: build/.packaging/$(TARDIR)/alertmanager | $(BUILD_OUTPUT_DIR)
	@cp $< $@

$(BUILD_OUTPUT_DIR)/alertmanager.yml: alertmanager.yml | $(BUILD_OUTPUT_DIR)
	@cp $< $@

.PHONY: all clean release
