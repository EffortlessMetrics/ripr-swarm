<!-- section: Fixed -->
- Rust: a new guard such as `if s.starts_with('-') { return Err(E::Minus); }` no longer stays unknown when a test asserts exactly the error it returns and no other exit returns that error. It reads `exposed` together with its return. Guards that call `starts_with`, `ends_with`, `contains` or `is_empty` are read this way (#5305).
