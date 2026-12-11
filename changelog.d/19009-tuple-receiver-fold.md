<!-- section: Fixed -->
- A Rust method that reads a tuple field (`self.0 * 2` changed to
  `self.0 + 2`) no longer reads `exposed` when the only asserted receiver is
  a tuple-struct literal at which both versions return the same value
  (`assert_eq!(Unicode(2).doubled(), 4)`). The finding reads `weakly_exposed`;
  a receiver at which the versions differ (`Unicode(5)`) keeps `exposed`
  (#19009).
