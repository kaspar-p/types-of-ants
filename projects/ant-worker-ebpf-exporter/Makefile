PROJECT = ant-worker-ebpf-exporter

EBPF_EXPORTER_VERSION=2.5.1
# The libbpf ebpf_exporter's release is built with, for the eBPF programs' headers.
LIBBPF_VERSION=1.5.0

ifeq ($(PROMETHEUS_OS),)
    $(error PROMETHEUS_OS is not set. Please define it.)
endif

ifeq ($(PROMETHEUS_ARCH),)
    $(error PROMETHEUS_ARCH is not set. Please define it.)
endif

ifeq ($(BUILD_OUTPUT_DIR),)
    $(error BUILD_OUTPUT_DIR is not set. Please define it.)
endif

# ebpf_exporter's name for each architecture's release, the kernel's for its vmlinux.h and
# __TARGET_ARCH_, and how `file` names its machine, to check the binary was built for it.
EBPF_ARCH_arm64=aarch64
EBPF_ARCH_amd64=x86_64
KERNEL_ARCH_arm64=arm64
KERNEL_ARCH_amd64=x86
ELF_MACHINE_arm64=ARM aarch64
ELF_MACHINE_amd64=x86-64
EBPF_ARCH=$(EBPF_ARCH_$(PROMETHEUS_ARCH))
KERNEL_ARCH=$(KERNEL_ARCH_$(PROMETHEUS_ARCH))
ELF_MACHINE=$(ELF_MACHINE_$(PROMETHEUS_ARCH))
ifeq ($(EBPF_ARCH),)
    $(error ebpf_exporter has no release for PROMETHEUS_ARCH $(PROMETHEUS_ARCH))
endif

# Apple's clang has no BPF target, Homebrew's LLVM does.
CLANG := $(shell for clang in clang "$$(brew --prefix llvm 2> /dev/null)/bin/clang"; do \
	"$$clang" -print-targets 2> /dev/null | grep -qw bpf && echo "$$clang" && break; done)

PROGRAMS=slab
CONFIGS=$(addsuffix .yaml,$(PROGRAMS))

INCLUDE=build/.packaging/include/$(KERNEL_ARCH)
LIBBPF_HEADERS=bpf_helpers.h bpf_helper_defs.h bpf_tracing.h bpf_core_read.h

-include ../../Common.mk

all: release

release: $(BUILD_OUTPUT_DIR)/ebpf_exporter $(addprefix $(BUILD_OUTPUT_DIR)/,$(addsuffix .bpf.o,$(PROGRAMS)) $(CONFIGS))
	@echo "built" >> /dev/stderr

clean:
	rm -rf build

build/.cache/:
	@mkdir -p $@

build/.packaging/:
	@mkdir -p $@

build/.cache/ebpf_exporter.$(EBPF_ARCH): | build/.cache/
	@cd build/.cache && \
	wget -N https://github.com/cloudflare/ebpf_exporter/releases/download/v$(EBPF_EXPORTER_VERSION)/ebpf_exporter.$(EBPF_ARCH)

# The kernel's types the programs are compiled against, relocated to each host's own by its BTF.
build/.cache/vmlinux-$(KERNEL_ARCH).h: | build/.cache/
	@wget -q -O $@ https://raw.githubusercontent.com/cloudflare/ebpf_exporter/v$(EBPF_EXPORTER_VERSION)/include/$(KERNEL_ARCH)/vmlinux.h

build/.cache/libbpf-$(LIBBPF_VERSION).tar.gz: | build/.cache/
	@wget -q -O $@ https://github.com/libbpf/libbpf/archive/refs/tags/v$(LIBBPF_VERSION).tar.gz

$(INCLUDE)/vmlinux.h: build/.cache/vmlinux-$(KERNEL_ARCH).h
	@mkdir -p $(dir $@)
	@cp $< $@

# Kept: as a pattern rule's output make would delete them after the build, as intermediate.
.PRECIOUS: $(INCLUDE)/bpf/%.h

$(INCLUDE)/bpf/%.h: build/.cache/libbpf-$(LIBBPF_VERSION).tar.gz
	@mkdir -p $(dir $@)
	@tar -xzf $< -O libbpf-$(LIBBPF_VERSION)/src/$*.h > $@

# A binary for another machine fails on the host with "Exec format error", after the deploy.
$(BUILD_OUTPUT_DIR)/ebpf_exporter: build/.cache/ebpf_exporter.$(EBPF_ARCH) | $(BUILD_OUTPUT_DIR)
	@cp $< $@
	@chmod +x $@
	@file -L $@ | grep -q '$(ELF_MACHINE)' || { echo "$@ is not built for $(ELF_MACHINE)" >&2; rm $@; exit 1; }

$(BUILD_OUTPUT_DIR)/%.bpf.o: %.bpf.c $(INCLUDE)/vmlinux.h $(addprefix $(INCLUDE)/bpf/,$(LIBBPF_HEADERS)) | $(BUILD_OUTPUT_DIR)
	@[ -n "$(CLANG)" ] || { echo "no clang with a BPF target, like Homebrew's: brew install llvm" >&2; exit 1; }
	@$(CLANG) -g -O2 -Wall -Werror -target bpf -D__TARGET_ARCH_$(KERNEL_ARCH) -I$(INCLUDE) -c $< -o $@

$(BUILD_OUTPUT_DIR)/%: % | $(BUILD_OUTPUT_DIR)
	@mkdir -p $(dir $@)
	@cp $< $@

.PHONY: all clean release
