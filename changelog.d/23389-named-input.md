<!-- section: Fixed -->
- Rust: a test that names its input or expected value by a constant beside it
  (`const SEATS: u32 = 0;`) no longer reads `exposed` when both versions give one
  value there; the plain number already read `weakly_exposed` (#23389). The same
  holds for a counted filter that casts its element (`**x as f64 >= 10.0`) on a
  list without the edge value (#23364), and for a
  sum that a negative element brings to the same total (#23612).
