<!-- section: Fixed -->
- A Rust assertion on a method or arithmetic of the changed function's value
  that gives one result for the old and the new value
  (`assert_eq!(size(100).max(5), 5)`, `size(100) * 0`) is no longer read as
  observing a changed comparison. The finding reads `weakly_exposed`;
  `size(100).max(1)`, the bare call and an operand that cannot be evaluated
  keep `exposed`. A boolean test of the value follows the same rule:
  `assert_eq!(size(100).is_positive(), true)` is capped because both versions
  answer `true`, while `assert_eq!(pick(10).is_some(), true)` keeps its
  reading when `is_some` is what tells the versions apart (#17872).
