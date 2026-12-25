<!-- section: Fixed -->
- Rust: `assert_eq!(parse("1").err().unwrap_or(E::Minus), E::Minus)` no longer confirms an added error return; the test's own fallback can supply the value (#21251).
