<!-- section: Fixed -->
- Rust: an exact pin such as `assert_eq!(weight(4), 12)` no longer reads
  `weakly_exposed` only because the test body also holds an unrelated nested
  `fn` that takes no parameters, binds nothing, runs no macro and is never
  named again. Any other nested `fn` keeps the conservative reading (#19467).
