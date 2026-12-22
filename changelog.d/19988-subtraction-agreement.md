<!-- section: Fixed -->
- Rust: an assertion that subtracts the owner's value from itself
  (`a - a`, `a.wrapping_sub(a)`, `a.saturating_sub(a)`, or two names
  bound to the same owner call) no longer reads `exposed`, since the difference is zero on both
  versions and observes no boundary (#19988).
