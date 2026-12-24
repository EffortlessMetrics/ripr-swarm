<!-- section: Fixed -->
- The gate decision, `ripr pr-ledger record` and the PR summary comment no
  longer present guidance as describing the head commit when the
  `review-comments` run receipt says the files it read were not that commit.
  The gate's `producer_subject` gains `worktree_limitation` and the decision
  carries a warning, so its status is not `pass`; the ledger record carries the
  same warning; the summary comment's last line says the evidence was read
  from a working tree that differs from the commit (#19107).
