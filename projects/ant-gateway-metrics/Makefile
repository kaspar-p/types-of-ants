PROJECT = ant-gateway-metrics

NGINXLOG_EXPORTER_VERSION=1.11.0

ifeq ($(PROMETHEUS_OS),)
    $(error PROMETHEUS_OS is not set. Please define it.)
endif

ifeq ($(PROMETHEUS_ARCH),)
    $(error PROMETHEUS_ARCH is not set. Please define it.)
endif

ifeq ($(BUILD_OUTPUT_DIR),)
    $(error BUILD_OUTPUT_DIR is not set. Please define it.)
endif

TARDIR=prometheus-nginxlog-exporter_$(NGINXLOG_EXPORTER_VERSION)_$(PROMETHEUS_OS)_$(PROMETHEUS_ARCH)
TARFILE=$(TARDIR).tar.gz

-include ../../Common.mk

all: release

release: $(BUILD_OUTPUT_DIR)/prometheus-nginxlog-exporter
	@echo "built" >> /dev/stderr

clean:
	rm -rf build

build/.cache/:
	@mkdir -p $@

build/.packaging/$(TARDIR)/:
	@mkdir -p $@

build/.packaging/$(TARDIR)/prometheus-nginxlog-exporter: build/.cache/$(TARFILE) | build/.packaging/$(TARDIR)/
	@tar -xvz -f build/.cache/$(TARFILE) -C build/.packaging/$(TARDIR)/

build/.cache/$(TARFILE): | build/.cache/
	@cd build/.cache && \
	wget -N https://github.com/martin-helmich/prometheus-nginxlog-exporter/releases/download/v$(NGINXLOG_EXPORTER_VERSION)/$(TARFILE)

$(BUILD_OUTPUT_DIR)/prometheus-nginxlog-exporter: build/.packaging/$(TARDIR)/prometheus-nginxlog-exporter | $(BUILD_OUTPUT_DIR)
	@cp build/.packaging/$(TARDIR)/prometheus-nginxlog-exporter $(BUILD_OUTPUT_DIR)/prometheus-nginxlog-exporter

.PHONY: all clean release
