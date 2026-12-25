<!-- section: Fixed -->
- Rust: a changed `return "0sec"` no longer reads `exposed` from a test of
  another input whose answer has the same text, such as
  `assert_eq!(f(3), "0sec")` when only `f(0)` takes the changed exit. The test
  passes on both versions, so the finding reads `weakly_exposed`. A test whose
  call takes the changed exit keeps `exposed`, and so does the test of a
  rewrite that no input tells apart (#20831).
