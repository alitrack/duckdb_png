.PHONY: clean clean_all

PROJ_DIR := $(dir $(abspath $(lastword $(MAKEFILE_LIST))))

EXTENSION_NAME=png

# v1.5.6 stable C API: entrypoint `png_init_c_api`, ABI C_STRUCT.
USE_UNSTABLE_C_API=0
TARGET_DUCKDB_VERSION=v1.5.6

# Rust unit tests run locally (see test.sh); the community CI only needs the
# build, so the SQL-logic test stage is a no-op here.
SKIP_TESTS=1

all: configure debug

# Include makefiles from DuckDB
include extension-ci-tools/makefiles/c_api_extensions/base.Makefile
include extension-ci-tools/makefiles/c_api_extensions/rust.Makefile

configure: venv platform extension_version

debug: build_extension_library_debug build_extension_with_metadata_debug
release: build_extension_library_release build_extension_with_metadata_release

test: test_debug
test_debug: test_extension_debug
test_release: test_extension_release

clean: clean_build clean_rust
clean_all: clean_configure clean
