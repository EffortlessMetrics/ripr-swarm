<!-- section: Fixed -->
- Rust: a test that imports `pretty_assertions::assert_eq` no longer reads
  `exposed` when another top-level statement fails on every run (such as
  `assert_eq!(1, 2)` or `assert!(false)`). The import used to switch that
  check off for the whole file. When an assertion macro of such a test may be
  bound to something else, ripr now reports the binding and not the failing
  statement (#20115).
