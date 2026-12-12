# Publishing

`ripr` is intentionally a single published package.

The full release checklist lives in [RELEASE.md](RELEASE.md). This page keeps
the short command sequence.

On native Windows, run `cargo xtask precommit` from the repository root. It
checks formatting in bounded rustfmt batches before running other gates. On
Unix, `cargo fmt --check` runs the formatting check alone.

Before publishing:

```bash
cargo check --workspace --all-targets
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
cargo doc --workspace --no-deps
cargo package -p ripr --list
cargo publish -p ripr --dry-run
```

Then publish:

```bash
cargo publish -p ripr
```

Verify `repository` points at the canonical GitHub repository before publishing.
Do not add a `homepage` that repeats it: cargo 1.100 warns with
`redundant_homepage`.
