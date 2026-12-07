<!-- section: Fixed -->
- A Rust test that passes the changed function's result through a one-argument
  test helper that never reads it, or that discards the result of a `bool`
  function whose whole body is an `if` chain, no longer grades the changed
  predicate `exposed` or `strongly_gripped` (#17066).
