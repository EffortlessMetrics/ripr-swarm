<!-- section: Fixed -->
- A Rust `return_value` finding no longer reads `exposed` because a test that
  calls the changed function, drops its result, and asserts on a field or
  local that merely shares a name with the changed expression
  (`let _ = v.is_stable(); assert_eq!(v.major, 1);`). Such a finding now reads
  `weakly_exposed`, so the agent loop no longer reports the gap as done. An
  assertion that compares the call's value keeps its credit (#17327).
