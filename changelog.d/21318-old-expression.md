<!-- section: Fixed -->
- Rust: a changed returned expression no longer reads `exposed` when the old one
  gives the tested value too through another function of the file, a constant
  in a module or an `impl`, `i64::from(..)` or an `unsafe` block. For example,
  `helper(n)` replaced by `n * 3` reads `weakly_exposed` beside
  `assert_eq!(f(4), 12)` when `helper(4)` is 12, and stays `exposed` when it is
  not. An old expression that ripr cannot work out keeps its reading (#21318).
