PROJECT = ant-archive-db

-include ../../Common.mk

all: release

# The image is built FROM ant-base-db, a local image: build it first. Its hosts are all arm64.
release: | $(BUILD_OUTPUT_DIR)
	@$(MAKE) -C ../ant-base-db image hand HAND_OUTPUT_DIR=$(abspath $(BUILD_OUTPUT_DIR))

clean:
	rm -rf build

.PHONY: all clean release
