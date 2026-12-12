<!-- section: Fixed -->
- A Rust test gated with `#[cfg(not(target_family = "wasm"))]` (or
  `not(target_arch = "wasm32")`) is no longer refused as "may change whether
  or how it runs". A plain host `cargo test` always compiles it, so its exact
  assertion is read like an ungated test's. A Cargo configuration that sets
  `[build] target` or `CARGO_BUILD_TARGET` keeps the refusal (#17399).
