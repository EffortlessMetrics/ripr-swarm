<!-- section: Fixed -->
- A Rust module directory named `target` (`src/target/mod.rs`,
  `tests/target/`) and a workspace member named `target` are analyzed again.
  `ripr check` took them for Cargo's build output, so a change there read as a
  complete run with nothing to check and tests there counted for nothing.
  `target` is now skipped by where it sits: beside a `Cargo.toml` or a `src/`,
  at the analysis root, or carrying Cargo's marker files. `editors/` and `xtask/` below a `src` are production
  modules too (#23446).
