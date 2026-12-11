<!-- section: Fixed -->
- Rust: an exact `assert_eq!(inc(weight(4)), 13)` through one uniquely resolved same-module integer helper that tells the old and new owner values apart now reads `exposed` instead of `weakly_exposed` (#19142). A helper that collapses the two values, cannot be read, is shadowed or imported, or sits in another module keeps the weak reading.
