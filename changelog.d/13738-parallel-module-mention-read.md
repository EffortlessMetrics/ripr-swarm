<!-- section: Changed -->
- `ripr check` on a large Rust workspace no longer reads module mentions on
  one thread. The check for test files no Cargo target reaches reads each
  loaded file's module declarations on the worker pool and skips the parse
  for a file that spells neither `mod` nor `include`. A warm `check` of a
  three-file change in polkadot-sdk (5,200 Rust files) went from about 8.2 s
  to 7.0 s with identical output (#13738).
