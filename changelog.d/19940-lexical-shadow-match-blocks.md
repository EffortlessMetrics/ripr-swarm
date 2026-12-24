<!-- section: Fixed -->
- Rust: in a test file ripr cannot parse, a `match` arm, `for`, `if let`,
  `while let`, closure parameter or nested `fn` parameter that binds the
  changed function's name now counts as a local binding, as `let` already
  did, so it can withhold that test's direct-call credit (#19494, #19940).
