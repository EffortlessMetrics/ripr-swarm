<!-- section: Fixed -->
- Rust: a changed write to a field or a `&mut` argument no longer reads
  `exposed` from an assertion on the written value where both versions leave the
  same thing. For example, `self.k *= 2;` changed to `self.k += 2;` and run on
  `C { k: 2 }` reads `weakly_exposed`, because the test passes on both versions.
  An input that separates the versions keeps `exposed` (#20986).
