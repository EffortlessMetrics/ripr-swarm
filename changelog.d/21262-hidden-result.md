<!-- section: Fixed -->
- Rust: a test that looks at the changed result only through a `match`, a
  closure, `contains` or a printed text no longer reads `exposed` when that look
  gives the same answer on both versions. For example,
  `f(10).map(|n| n + 1).unwrap_or(11)` is 11 whether `n > 10` or `n >= 10`
  decides, so it reads `weakly_exposed`; `unwrap_or(0)` keeps `exposed` (#21262).
