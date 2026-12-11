<!-- section: Fixed -->
- A Rust `return_value` finding no longer reads `exposed` because a test that
  only shares the changed function's file, and calls nothing that reaches it,
  asserts on an upper-case crate constant the changed expression also names
  (`assert_eq!(units.len() as u64 * MIB, ..)` beside `self.0 >= MIB`). Such a
  finding now reads `weakly_exposed`. A test that calls the function, directly
  or through a helper in the crate, and asserts on the result keeps its credit
  (#18943).
