<!-- section: Fixed -->
- Rust: an exact `Err(..)` check counts for a changed error return only when the test's whole-number inputs reach that return. A direct call, a forwarding caller or a receiver built in the test (`run(98)`, `P::default().check(98)`) that takes another exit with the same error variant now reads `weakly_exposed` instead of `exposed` (#22209).
