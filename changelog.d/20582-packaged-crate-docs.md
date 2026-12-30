<!-- section: Internal / CI -->
- `cargo xtask publish-dry-run` builds the documentation of both packaged crates and refuses a pair whose docs do not build. Four doc links that pointed at private or absent items no longer stop `cargo doc` for `ripr` and `ripr-contract` (#20582).
