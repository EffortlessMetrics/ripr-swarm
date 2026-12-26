<!-- section: Fixed -->
- Rust: `assert_eq!(Square(3.0).area(), 9.0)` now counts as an exact check of `area`, as `Square(3)` and a local that holds the object already did (#21780).
