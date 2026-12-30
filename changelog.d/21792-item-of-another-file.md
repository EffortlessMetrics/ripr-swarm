<!-- section: Fixed -->
- Rust: a changed function that uses a constant, a plain function or a struct of
  another file of the crate no longer reads `exposed` when every test passes on
  both versions. For `n + GAP`, changed from `n * GAP` with `GAP` 2 in
  `limits.rs`, a test of 2 keeps no credit and a test of 3 does (#21792).
