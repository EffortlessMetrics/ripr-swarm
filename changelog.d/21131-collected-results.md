<!-- section: Fixed -->
- Rust: a test that keeps several results of the changed function in one local
  and compares only one that both versions agree on no longer reads `exposed`.
  For example, `n > 10` changed to `n >= 10` beside
  `let both = vec![f(10), f(11)]; assert_eq!(both[1], true)` reads
  `weakly_exposed`, because the test passes on both versions. Comparing
  `both[0]` keeps `exposed` (#21131).
