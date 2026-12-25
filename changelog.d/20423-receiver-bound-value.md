<!-- section: Fixed -->
- Rust: a changed calculation no longer reads `exposed` when the asserted
  receiver holds a value both versions answer alike and the test binds it to a
  local (`let z = ByteSize(0); assert_eq!(z.part(), 0)`), builds it with
  `Type::default()` or `Type::from(0)`, or passes a local to a constructor. The
  finding reads `weakly_exposed`. A receiver at which the versions differ keeps
  `exposed` (#20423).
