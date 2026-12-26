<!-- section: Fixed -->
- Rust: repo-scoped analysis (`ripr pilot`, the repo formats, editor seam
  diagnostics and the library's `check_workspace_repo`) no longer credits a
  test that ripr can show a default `cargo test` does not run, such as one in
  an undeclared file under `src/tests/` or in a `test = false` target, and
  `ripr rerun --changed-test` refuses such a file; `ripr check` already dropped
  it on a diff (#6979).
