<!-- section: Fixed -->
- Rust: a new guard `return Err(E::Invalid(0));` now reads `exposed` when an exact `assert_eq!` pins it and the owner's other exits convert their errors into another variant, as in `s.parse().map_err(|_| E::Other)`, `.ok_or(E::Other)` or `.ok_or_else(|| E::Other)`. Before, the finding stayed weak and the next step asked for the assertion the test already made (#15274).
