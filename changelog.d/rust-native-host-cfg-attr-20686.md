<!-- section: Fixed -->
- Rust: `#[cfg_attr(target_family = "wasm", wasm_bindgen_test)]` beside
  `#[test]` no longer withholds credit from the test's assertions. A plain
  `cargo test` builds for the host, where the attribute applies nothing.
  (#20686)
