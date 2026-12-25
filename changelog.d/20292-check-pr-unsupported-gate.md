<!-- section: Internal / CI -->
- `cargo xtask check-pr` refuses a failed gate that has no origin/main command
  as `NOT_PROVEN` before it runs git or creates a comparison worktree. Unit
  tests with a made-up gate no longer check out the repository or report
  `INHERITED` (#20292).
