PROJECT = ant-monitor

PROMETHEUS_VERSION=3.11.2
CONSUL_TEMPLATE_VERSION=0.43.1

ifeq ($(PROMETHEUS_OS),)
    $(error PROMETHEUS_OS is not set. Please define it.)
endif

ifeq ($(PROMETHEUS_ARCH),)
    $(error PROMETHEUS_ARCH is not set. Please define it.)
endif

ifeq ($(HASHICORP_ARCH),)
    $(error HASHICORP_ARCH is not set. Please define it.)
endif

TARDIR=prometheus-$(PROMETHEUS_VERSION).$(PROMETHEUS_OS)-$(PROMETHEUS_ARCH)
TARFILE=$(TARDIR).tar.gz
CONSUL_TEMPLATE_ZIP=consul-template_$(CONSUL_TEMPLATE_VERSION)_linux_$(HASHICORP_ARCH).zip

CONFIGS=prometheus.yml.ctmpl alerts.yaml.ctmpl

-include ../../Common.mk

all: release

release: $(BUILD_OUTPUT_DIR)/prometheus $(BUILD_OUTPUT_DIR)/consul-template $(addprefix $(BUILD_OUTPUT_DIR)/,$(CONFIGS))
	@echo "built" >> /dev/stderr

clean:
	rm -rf build

build/.cache/:
	@mkdir -p $@

build/.packaging/:
	@mkdir -p $@

build/.packaging/$(TARDIR)/: build/.cache/$(TARFILE) | build/.packaging/
	@tar -xvz -f build/.cache/$(TARFILE) -C build/.packaging/

build/.cache/$(TARFILE): | build/.cache
# For example: https://github.com/prometheus/prometheus/releases/download/v3.11.2/prometheus-3.11.2.darwin-arm64.tar.gz
	@cd build/.cache && \
	wget -N https://github.com/prometheus/prometheus/releases/download/v$(PROMETHEUS_VERSION)/$(TARFILE)

$(BUILD_OUTPUT_DIR)/prometheus: | $(BUILD_OUTPUT_DIR) build/.packaging/$(TARDIR)
	@cp build/.packaging/$(TARDIR)/prometheus $(BUILD_OUTPUT_DIR)/prometheus

build/.cache/$(CONSUL_TEMPLATE_ZIP): | build/.cache/
	@cd build/.cache && \
	wget -N https://releases.hashicorp.com/consul-template/$(CONSUL_TEMPLATE_VERSION)/$(CONSUL_TEMPLATE_ZIP)

build/.packaging/consul-template: build/.cache/$(CONSUL_TEMPLATE_ZIP) | build/.packaging/
	@unzip -o -q build/.cache/$(CONSUL_TEMPLATE_ZIP) consul-template -d build/.packaging/

$(BUILD_OUTPUT_DIR)/consul-template: build/.packaging/consul-template | $(BUILD_OUTPUT_DIR)
	@cp $< $@

$(BUILD_OUTPUT_DIR)/%: % | $(BUILD_OUTPUT_DIR)
	@cp $< $@

.PHONY: all clean release
