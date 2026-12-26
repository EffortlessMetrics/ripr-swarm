<!-- section: Fixed -->
- Rust: a changed comparison no longer reads `exposed` from an assertion on a
  method result both branches give, such as `assert_eq!(tiers(10).len(), 2)`
  when each branch returns two elements, or `rate(10).unwrap_or(5)` when the
  branches are `Some(5)` and `None`. The test passes on both versions, so the
  finding reads `weakly_exposed`. An assertion the branches answer differently
  keeps `exposed` (#20307).
