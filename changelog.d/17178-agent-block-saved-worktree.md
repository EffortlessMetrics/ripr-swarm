<!-- section: Changed -->
- The `ripr init --agents` block's manual find-and-verify loop now checks
  saved, uncommitted source with one fixed `--base` commit and
  `--worktree`, instead of asking for a commit first. It notes that a new
  untracked file needs `git add -N`, and guided repair still works from
  committed code (#17178).
