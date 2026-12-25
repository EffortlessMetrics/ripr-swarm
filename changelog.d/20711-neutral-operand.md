<!-- section: Fixed -->
- Rust: a changed `*`, `/`, `+` or `-` no longer reads `exposed` when every test runs it with a right operand of one or zero, where both operators give the same value, behind a float cast, a `T::from(..)` or an enum method. A test with another operand keeps `exposed` (#20711).
