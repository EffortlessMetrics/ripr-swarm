<!-- section: Fixed -->
- Rust: repo-scoped analysis (`ripr pilot`, the repo formats, editor seam
  diagnostics and the library's `check_workspace_repo`) no longer credits a
  test that ripr can show a default `cargo test` does not run, such as one in
  an undeclared file under `src/tests/` or in a `test = false` target, and
  `ripr rerun --changed-test` refuses such a file; `ripr check` already dropped
  it on a diff (#6979). Trybuild pass files
  keep their credit when the runner file is a live Cargo test target; a runner
  function that is `#[ignore]`d or compiled out (`cfg(any())`) no longer
  credits them. A registered directory-style custom harness keeps its credit in
  repo scans, and a diff, which used to drop it, now reads it the way it reads
  the flat `tests/<name>.rs` form.
