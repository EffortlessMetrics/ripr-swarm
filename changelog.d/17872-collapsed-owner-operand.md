<!-- section: Fixed -->
- A Rust assertion on a method or arithmetic of the changed function's value
  that gives one result for the old and the new value
  (`assert_eq!(size(100).max(5), 5)`, `size(100) * 0`,
  `size(100).is_positive()`) is no longer read as observing a changed
  comparison. The finding reads `weakly_exposed`; `size(100).max(1)` and the
  bare call keep `exposed` (#17872). An operand the
  analyzer cannot evaluate for both versions, such as
  `pick(10).is_some()` on an `Option`, keeps the reading it had.
