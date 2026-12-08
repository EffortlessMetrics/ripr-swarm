<!-- section: Fixed -->
- The #17066 masked owner-value readings no longer demote a Rust test that
  still discriminates: a helper call the test may have rebound to a local
  (a deferred `let`, a closure or `match` parameter) or brought in by a glob
  import keeps the forwarding reading, and an `if` chain whose comparison,
  `!` or `%` may run a user operator keeps its strong grip. A raw-spelled
  call such as `r#ignore(..)` now reads the file's helper (#17276, #17184).
