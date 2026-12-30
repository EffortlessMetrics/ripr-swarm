<!-- section: Fixed -->
- Rust: a test that pins a `match` arm's value is now seen when an earlier arm
  carries a condition (`0 if p >= 100 => ..`) that the test's input cannot
  reach, or has an unbraced `if` or `match` body without a comma. `ripr check`
  read `weakly_exposed` for a change of `_ => 2`, and `ripr repair` could ask
  for a test that already exists (#22773).
