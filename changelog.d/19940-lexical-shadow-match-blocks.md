<!-- section: Fixed -->
- Rust: a `match` arm, `for`, `if let`, `while let`, closure parameter or
  nested `fn` parameter in a test that binds the changed function's name now
  counts as a local binding, as `let` already did, so it can withhold credit
  from that test (#19494, #19940).
