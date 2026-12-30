<!-- section: Fixed -->
- Rust: a changed return value no longer reads `exposed` from an assertion at an
  input where both versions return the same thing, when the value is built by
  `format!`, a tuple struct, a `match` arm, a cast to `f64`, `sum()` or a
  `return`. For example, `format!("v{}", n * 2)` changed to
  `format!("v{}", n + 2)` and asserted at 2 reads `weakly_exposed`, because the
  test passes on both versions. An input that separates the versions keeps
  `exposed`, and so does a test of another function that calls the changed one,
  in any file (#20956).
