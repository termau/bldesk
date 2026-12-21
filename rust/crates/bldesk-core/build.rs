//! Pure-Rust OpenAPI codegen entry point (owned by `@core-api`).
//!
//! Reads `../../../openapi.json` and emits `$OUT_DIR/openapi_gen.rs`.

fn main() {
    println!("cargo:rerun-if-changed=../../../openapi.json");
}
