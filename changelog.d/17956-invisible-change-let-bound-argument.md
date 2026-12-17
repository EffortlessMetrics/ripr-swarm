<!-- section: Fixed -->
- A Rust return-value change no longer reads `exposed` from a test whose only
  call cannot tell the versions apart when the input is bound first
  (`let n = 0; assert_eq!(scale(n), 0)` for `n * 2` to `n * 3`). Such a
  finding reads `weakly_exposed`, as it already did for `scale(0)`; a bound
  input that does separate the versions keeps `exposed` (#17956).
