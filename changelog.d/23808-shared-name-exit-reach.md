<!-- section: Fixed -->
- A Rust test that only shares a name with a changed line, such as `u64::MAX`
  or a constant, is no longer credited when the line sits under a condition or
  after an early exit and the test's call is not shown to run it. With a
  changed `return u64::MAX;` in a `let ... else`, `assert_eq!(f(2), u64::MAX)`
  read `exposed` though it passes before and after the edit. Some tests that do
  run such a line, through a guard or argument `ripr` does not read, also lose
  the credit (#23808).
