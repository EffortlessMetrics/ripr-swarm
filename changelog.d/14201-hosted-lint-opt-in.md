<!-- section: Internal / CI -->
- `RIPR_PRECOMMIT_HOSTED_LINT=1` lets local `cargo xtask precommit` leave the
  workspace, `ripr` package and Rust-only `ripr` library Clippy to the hosted
  `Focused checks` job, which took about 1,650 s of a 3,143 s run on a small
  host. Such a run reports `hosted_lint_pending` instead of `pass`, lists the
  steps it left out and prints the command that starts the hosted job.
  `xtask` and other packages are still linted locally. The default run is
  unchanged (#14201).
