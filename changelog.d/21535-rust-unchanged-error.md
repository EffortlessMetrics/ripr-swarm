<!-- section: Fixed -->
- Rust: the error a one-line guard returns no longer reads `exposed` when only
  the guard's condition moved and every test passes on both versions. For
  `if n <= 5 { return Err(E::Low); }`, changed from `n < 5`, a test of 1 keeps no
  credit and a test of 5 does. `v.get(i)` and `eq_ignore_ascii_case` are read
  too (#21535).
