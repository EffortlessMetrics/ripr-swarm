<!-- section: Fixed -->
- `ripr check` no longer re-parses a related Rust test body for every
  `assert_eq!` on a `str::parse` result when admitting whether the assertion
  observes the owner (#22234).