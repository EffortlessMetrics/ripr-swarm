<!-- section: Docs -->
- `CONTRIBUTING.md` step 4 now points focused Rust work at the package- and
  target-scoped test route and `cargo xtask check-fast`, and notes that the full
  `ripr` lib-test build peaks around 13-14 GB RSS; the workspace-wide
  `cargo check --workspace --all-targets` and `cargo test --workspace` commands
  are kept as the option for machines with at least 16 GB free or for CI parity
  (#17930).
