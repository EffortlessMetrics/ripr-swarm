<!-- section: Fixed -->
- A Python edit that changes the literal argument of a call to a local closure
  (`permitted("medication")` to `permitted("note")`) no longer reads `exposed`
  when the closure returns on a guard (`user is None or ...`) that every strong
  related call settles, such as tests that never pass a `user`. It reads
  `weakly_exposed` and names the input that would read the argument (#18096).
