<!-- section: Fixed -->
- Rust: a brace inside a string no longer turns an equality into a whole-object comparison. `assert_eq!(s.name(), "{buf}")` or `format!("{}", s)` after `s.add(7)` no longer reads as noticing every write `add` makes, so such a change reads `weakly_exposed`; `format!("{:?}", s)` and a struct literal keep their reading (#20707).
