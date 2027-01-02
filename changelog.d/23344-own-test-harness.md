<!-- section: Fixed -->
- Rust: a `#[test]` in a library or binary with `harness = false` no longer reads `exposed`. Cargo runs it only when the crate brings its own test runner; the reason now names the setting. (#23344)
