<!-- section: Fixed -->
- A Rust receiver bound by `Type::constructor(..).unwrap()`, `.expect(..)` or
  `?` is typed again when the constructor declares `Option<Self>` or
  `Result<Self, _>`, so a test that asserts on a method of it no longer reads
  "No test is seen calling ..." (#20447).
