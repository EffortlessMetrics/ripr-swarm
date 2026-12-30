<!-- section: Fixed -->
- Rust: a bare `assert!` on a changed condition that an earlier `if .. { return; }` (or another shape that can skip it) may not run is no longer credited as a weak check. The finding now names the guard instead of asking for an `assert_eq!` that the same guard would also skip (#19988).
