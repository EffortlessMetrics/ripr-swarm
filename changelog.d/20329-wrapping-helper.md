<!-- section: Fixed -->
- Rust: an assertion that reads only the shape a test's own helper builds around
  the changed function's value no longer reads `exposed`. For example,
  `assert_eq!(wrap(over(10)).is_ok(), true)` beside `fn wrap(v: bool) ->
  Result<bool, ()> { Ok(v) }` passes whatever `over` returns. So does
  `over(10).map(|_| 7).await`, whose closure drops the value (#20329).
