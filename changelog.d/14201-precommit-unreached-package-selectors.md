<!-- section: Internal / CI -->
- Local `cargo xtask precommit` no longer builds a package's test targets only to list `covered_by` test names when the change set cannot reach that package (its directory and the files it compiles through `#[path]` or `include!`). A one-line `crates/ripr/src` edit skips the `xtask` and `repo-policy` builds; hosted qualification still lists every selector (#14201).
