<!-- section: Internal / CI -->
- `cargo xtask check-parallel-build-dir` refuses a Cargo target or build directory that is shared with, or aliased (including through a symlink) to, another registered git worktree, and `docs/agent-context/validation.md` documents private per-worktree directories for parallel local proofs (#18026).
