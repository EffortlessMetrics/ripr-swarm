<!-- section: Docs -->
- `CONTRIBUTING.md` step 4 now points focused Rust work at the package- and
  target-scoped test route and `cargo xtask check-fast`, and notes that the unit-test
  build of the `ripr` library peaks around 13-14 GB RSS (so `check-fast`'s
  Clippy is narrower, can still type-check `ripr`'s test targets, and its peak
  memory has not been measured); the workspace-wide
  `cargo check --workspace --all-targets` and `cargo test --workspace` commands
  are kept as the option for machines with enough memory available or for CI parity
  (#17930).
