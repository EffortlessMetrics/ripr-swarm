<!-- section: Fixed -->
- Rust: when only the default in `field: value.unwrap_or(K)` changes, a test that
  reads the field and expects a value that is neither the old nor the new default
  no longer reads `exposed`. That test never used the default. (#21142)
