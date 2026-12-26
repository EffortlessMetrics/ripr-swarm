<!-- section: Fixed -->
- Rust: `assert_eq!(Size::mib(4).get(), Size::mib(4).0)` no longer reads as a pin of a changed `Size::mib`: both sides read the same changed value. It reads `weakly_exposed` for a type with one number field (#20712).
