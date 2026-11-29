PROJECT = ant-sawmill

LOKI_VERSION=3.7.11

ifeq ($(PROMETHEUS_OS),)
    $(error PROMETHEUS_OS is not set. Please define it.)
endif

ifeq ($(PROMETHEUS_ARCH),)
    $(error PROMETHEUS_ARCH is not set. Please define it.)
endif

ifeq ($(BUILD_OUTPUT_DIR),)
    $(error BUILD_OUTPUT_DIR is not set. Please define it.)
endif

LOKI_NAME=loki-$(PROMETHEUS_OS)-$(PROMETHEUS_ARCH)
LOKI_ZIP=$(LOKI_NAME).zip

-include ../../Common.mk

all: release

release: $(BUILD_OUTPUT_DIR)/loki $(BUILD_OUTPUT_DIR)/loki.yaml
	@echo "built" >> /dev/stderr

clean:
	rm -rf build

build/.cache/:
	@mkdir -p $@

build/.packaging/:
	@mkdir -p $@

build/.cache/$(LOKI_ZIP): | build/.cache/
# For example: https://github.com/grafana/loki/releases/download/v3.7.11/loki-linux-arm64.zip
	@cd build/.cache && \
	wget -N https://github.com/grafana/loki/releases/download/v$(LOKI_VERSION)/$(LOKI_ZIP)

build/.packaging/$(LOKI_NAME): build/.cache/$(LOKI_ZIP) | build/.packaging/
	@unzip -o -q build/.cache/$(LOKI_ZIP) $(LOKI_NAME) -d build/.packaging/

$(BUILD_OUTPUT_DIR)/loki: build/.packaging/$(LOKI_NAME) | $(BUILD_OUTPUT_DIR)
	@cp $< $@

$(BUILD_OUTPUT_DIR)/loki.yaml: loki.yaml | $(BUILD_OUTPUT_DIR)
	@cp $< $@

.PHONY: all clean release
