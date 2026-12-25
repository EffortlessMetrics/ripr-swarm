<!-- section: Fixed -->
- Rust: a function whose body was replaced by one constant (`None`, `0`,
  `String::new()`) no longer reads `exposed` when the test expects that same
  constant, because the new version passes that test for every input. It keeps
  the credit when ripr can read that the old body returned something else
  there, and for a test that the same diff adds or edits. (#21004)
