<!-- section: Fixed -->
- Rust: a test that hands its inputs to a small check, such as `check(12, true)`
  with `fn check(n: i64, want: bool) { assert_eq!(fizz(n), want); }`, or runs
  over a table of them no longer reads `exposed` when every input gives the same
  value with the old and the new code. One input that tells them apart keeps the
  credit. An `Option` argument and a comparison of texts are read the same way,
  and so is a call the diff removes from the returned expression (#21474).
