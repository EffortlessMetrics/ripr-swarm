<!-- section: Fixed -->
- Rust: a slice-counter boundary now reads a call row only from a one-line
  `assert_eq!` that compares the call itself with an expected value made of
  constants that agrees with the counter. A row that binds the result to a
  local first, expects the same error on both versions or uses a redefined
  `Ok` or `Err` no longer counts toward `exposed` (#14372, #19593).
