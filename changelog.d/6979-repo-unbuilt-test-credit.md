<!-- section: Fixed -->
- Rust: repo-scoped analysis (`ripr pilot`, the repo formats, editor seam
  diagnostics and the library's `check_workspace_repo`) no longer credits a
  test in a file that no Cargo target compiles, such as an undeclared file
  under `src/tests/`; `ripr check` already dropped it on a diff (#6979).
