<!-- section: Fixed -->
- A Rust test whose assertion has text after its first expression, such as a
  custom `assert_eq!(a => b)` macro, no longer stops the Rust analysis with an
  internal error (#17514).
