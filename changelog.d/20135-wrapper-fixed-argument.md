<!-- section: Fixed -->
- Rust: a changed function is no longer read as `exposed` when the tests reach
  it only through a wrapper that always hands it an input at which the old and
  new code agree, such as `fn heavy(count: u32) -> u32 { weight(0) }` under
  `assert_eq!(heavy(5), 0)`. The same holds for `weight(count - count)`, for a
  wrapper that ignores one of its parameters, and through more than one
  forwarding wrapper. A wrapper that passes an input where the versions differ
  keeps `exposed` (#20135).
