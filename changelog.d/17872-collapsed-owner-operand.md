<!-- section: Fixed -->
- A Rust assertion on a method or arithmetic of the changed function's value
  that gives one result for the old and the new value
  (`assert_eq!(size(100).max(5), 5)`, `size(100) * 0`) is no longer read as
  observing a changed comparison. The finding reads `weakly_exposed`;
  `size(100).max(1)`, the bare call and an operand that cannot be evaluated
  keep `exposed`. An equality over a boolean `is_*()` test of the value
  (`assert_eq!(size(100).is_positive(), true)`) now reads the same as
  `assert!(size(100).is_positive())`, a relational check, whatever the two
  versions answer (#17872).
