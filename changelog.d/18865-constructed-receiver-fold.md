<!-- section: Fixed -->
- A Rust method that reads a tuple field (`self.0 == 0` changed to
  `self.0 == 2`) no longer reads `exposed` when the only asserted receiver is
  built by the type's own constructor fn and both versions return the same
  value at what it stores (`assert_eq!(ByteSize::b(0).is_zero(), false)`,
  where `b` stores `n + 1`). The finding reads `weakly_exposed`; a receiver
  at which the versions differ (`ByteSize::b(1)`) keeps `exposed` (#18865).
