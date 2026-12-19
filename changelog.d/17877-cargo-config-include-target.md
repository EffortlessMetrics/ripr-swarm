<!-- section: Fixed -->
- A Rust test gated with `#[cfg(not(target_family = "wasm"))]` keeps the
  "may change whether or how it runs" refusal when a `.cargo/config.toml`
  has an `include` key. Cargo merges the included files, and one of them may
  set `[build] target`, so the test may not be compiled at all (#17877).
