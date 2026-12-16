<!-- section: Fixed -->
- A whole-object equality that only compares a projection of the receiver
  (`assert_eq!(s.history(), ..)`) no longer confirms a deleted free-function call
  that lends the receiver (`refresh_store(&mut *self)`, `util::refresh_store(self)`,
  `set_low(&mut self.low, ..)`) unless the projection reads a field the call
  writes. Such a call now reads `weakly_exposed` instead of `exposed`. A call
  that lends only `&mut self.field` writes just those fields, so a projection
  that reads them still confirms it (#6753).
