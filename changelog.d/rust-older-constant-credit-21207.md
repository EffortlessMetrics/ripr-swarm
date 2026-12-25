<!-- section: Fixed -->
- Rust: a test that expects the constant a body was replaced by no longer reads
  `exposed` when that constant is a float or a `default()`, or when the old body
  could exit through a `?` inside a macro. A changed `unwrap_or` default is no
  longer credited to a test that puts the expected value into the field itself.
  (#21207)
