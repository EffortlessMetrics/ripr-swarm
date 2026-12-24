<!-- section: Fixed -->
- Rust: a slice-counter boundary no longer reads `exposed` through a call
  row whose own `assert_eq!` cannot establish the result: an expected value
  that contradicts the counter (such as the same error on both versions),
  one that is not made of constants, or one using a redefined `Ok` or `Err`
  (#14372, #19593).
