# Publishing

`ripr` is the one user-facing package. Its support crate `ripr-contract` is
published in lockstep with it.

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
cargo xtask publish-dry-run
```

Then publish from the publish stage, `ripr-contract` first, following
[RELEASE.md](RELEASE.md). Do not run a plain `cargo publish` of the checkout.

Verify `repository` points at the canonical GitHub repository before publishing.
Do not add a `homepage` that repeats it: cargo 1.100 warns with
`redundant_homepage`.
