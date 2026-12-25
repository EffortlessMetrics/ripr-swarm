<!-- section: Fixed -->
- Rust: a changed letter case, width, fill, alignment or precision no longer
  reads `exposed` when the test's input prints the same text either way. For
  example, `format!("{:03}", n)` changed to `format!("{:02}", n)` reads
  `weakly_exposed` beside `assert_eq!(f(123), "123")`, and stays `exposed`
  beside `assert_eq!(f(7), "07")` (#21438).
