<!-- section: Fixed -->
- Rust: an exact assertion at an input where the old and new code return the same value no longer reads `exposed` because the function has another exit. With `if n > 100 { return None; }` above `Some(n * 2)` changed to `Some(n * 3)`, a test that checks only `bump(0) == Some(0)` now reads `weakly_exposed`; `bump(2) == Some(6)` stays `exposed` (#20528).
