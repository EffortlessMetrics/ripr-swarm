<!-- section: Fixed -->
- A Rust method that reads a tuple field (`self.0 / 2` changed to
  `self.0 / 4`) no longer reads `exposed` when the only asserted receiver is
  built by the type's own constructor fn and both versions return the same
  value at what it stores (`assert_eq!(ByteSize::b(0).part(), 0)`, where `b`
  stores `n + 1`). The finding reads `weakly_exposed`; a receiver at which
  the versions differ (`ByteSize::b(3)`) keeps `exposed` (#18865).
