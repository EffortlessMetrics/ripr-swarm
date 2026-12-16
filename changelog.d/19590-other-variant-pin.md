<!-- section: Fixed -->
- Rust: an exact pin naming `None` or `Err(..)` on a call where both the old and the new owner return `Some(..)` or `Ok(..)` no longer reads `exposed`; the test fails on either version (#19590).
