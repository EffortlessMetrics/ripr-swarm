<!-- section: Fixed -->
- Rust: a boundary check no longer reads `exposed` when the test overwrites
  the local holding the owner's result before asserting on it through a tuple
  or slice assignment (`(got, _) = (true, 0)`) or through `clone_from` on a
  `let mut` local (#20121).
