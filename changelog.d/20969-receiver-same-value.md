<!-- section: Fixed -->
- Rust: a changed method that returns text, an `Option`, a `Result`, a tuple or
  a struct no longer reads `exposed` from an assertion on a receiver for which
  both versions return the same thing. For example, `Some(self.k * 2)` changed
  to `Some(self.k + 2)` and asserted on `C { k: 2 }` reads `weakly_exposed`,
  because the test passes on both versions. A receiver that separates the
  versions keeps `exposed` (#20969).
