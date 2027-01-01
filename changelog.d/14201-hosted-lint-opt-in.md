<!-- section: Internal / CI -->
- `RIPR_PRECOMMIT_HOSTED_LINT=1` lets local `cargo xtask precommit` on Linux
  leave the workspace, `ripr` package and Rust-only `ripr` library Clippy to
  the hosted `Focused checks` job, which took about 1,650 s of a 3,143 s run
  on a small host. Such a run reports `hosted_lint_pending` instead of `pass`,
  lists the steps it left out and prints the command that starts the hosted
  job once the changes are committed and pushed. In a per-package plan `xtask`
  and other packages are still linted locally; a workspace plan is left to
  the hosted job whole, `xtask` included. The default run is unchanged, and
  the variable is ignored on Windows and macOS (#14201).
