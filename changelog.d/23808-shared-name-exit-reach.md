<!-- section: Fixed -->
- A Rust equality assertion that only shares a name with a changed early
  `return`, such as `u64::MAX`, no longer counts as observing it when the owner
  spells that name elsewhere and the test's call is not shown to run the line.
  With a changed `return u64::MAX;` in a `let ... else`,
  `assert_eq!(f(2), u64::MAX)` read `exposed` though it passes before and after
  the edit. Some tests that do run such a line, through a guard or argument
  `ripr` does not read, also lose the credit (#23808).
