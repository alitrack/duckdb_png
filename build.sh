#!/bin/bash
set -euo pipefail
cd "$(dirname "$0")"
case ${1:-native} in
 native) cargo build --release --locked
 platform=linux_amd64; lib=target/release/libpngsql.so; out=target/png.duckdb_extension;;
 wasm) RUSTFLAGS="-C relocation-model=pic -C linker=$PWD/tools/link" cargo build --release --locked --target wasm32-unknown-emscripten
 platform=wasm_eh; lib=target/wasm32-unknown-emscripten/release/pngsql.wasm; out=target/png.duckdb_extension.wasm;;
 *) exit 2;;
esac
# DuckDB C_STRUCT footer in a valid WebAssembly custom section.
{
 cat "$lib"
 printf '\x00\x93\x04\x10duckdb_signature\x80\x04'
 printf '%-32s' '' '' '' C_STRUCT v0.1.0 v1.5.6 "$platform" 4 | tr ' ' '\000'
 head -c 256 /dev/zero
} > "$out"
