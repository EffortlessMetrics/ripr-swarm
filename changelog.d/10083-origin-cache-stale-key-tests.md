<!-- section: Internal / CI -->
- Tests pin when the worktree diff origin cache must not answer: a branch
  switch to another commit, an edited or unreadable `analysis.base_ref`, and a
  deleted base ref. A switch between branches at one commit is served, checked
  against a fresh merge base (#10083).
