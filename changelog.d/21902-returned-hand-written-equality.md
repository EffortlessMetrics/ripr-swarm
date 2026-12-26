<!-- section: Fixed -->
- Rust: `assert_eq!` on a returned enum or struct with a hand-written `PartialEq` no longer reads `exposed` when that `eq` may treat the old and new values as equal; the finding says so and points to `matches!` or the changed field. The credit stays when `eq` can be read as telling the two values apart, such as a comparison of discriminants or of every field (#21902).
