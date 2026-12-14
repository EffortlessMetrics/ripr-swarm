<!-- section: Fixed -->
- A Rust `return_value` finding no longer reads `exposed` because a test that
  only shares the changed function's file, and calls nothing that reaches it,
  asserts on an upper-case crate constant the changed expression also names
  (`assert_eq!(units.len() as u64 * MIB, ..)` beside `self.0 >= MIB`). Such a
  finding now reads `weakly_exposed`. A test that calls the function, directly
  or through a production helper it calls by name, keeps its credit; one that
  reaches it only through a test-only or aliased helper reads `weakly_exposed`
  (#18943).
