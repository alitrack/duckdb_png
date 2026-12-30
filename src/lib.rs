// Native (cdylib) build root. All code lives in src/impl.rs so the
// Wasm `--example` build (src/wasm_lib.rs) can reuse it.
mod engine;
