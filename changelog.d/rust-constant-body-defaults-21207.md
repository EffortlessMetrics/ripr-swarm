<!-- section: Fixed -->
- Rust: a function whose body was replaced by `Default::default()`, `0.0`,
  `HashMap::new()` or an empty `Vec` no longer reads `exposed` when the test
  expects that same default, because the new version passes that test for every
  input. The same holds for `Some(vec![x?])` replaced by `None`. (#21207)
