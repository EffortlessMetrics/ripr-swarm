<!-- section: Fixed -->
- Rust: a changed write to a value in a `Mutex` no longer reads `exposed` from an
  assertion on that value where both versions leave the same thing. For example,
  `*self.t.lock().unwrap() = n * 2;` changed to `n + 2` and run on 2 reads
  `weakly_exposed`, because the test passes on both versions. An input that
  separates the versions keeps `exposed` (#23301).
