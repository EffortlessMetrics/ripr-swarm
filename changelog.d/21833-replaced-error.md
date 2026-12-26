<!-- section: Fixed -->
- Rust: a test that replaces the returned error before it checks it (`g(9).map_err(m)`, `.or(..)`, `.or_else(..)`, `Err::<_, E>(..)`) no longer reads `exposed`, also when the check stands in a helper beside the test (#21833).
