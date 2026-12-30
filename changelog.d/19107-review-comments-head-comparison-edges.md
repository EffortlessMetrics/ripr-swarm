<!-- section: Fixed -->
- `ripr review-comments` no longer offers a reusable identity for a run that
  did not show the files it read are the `--head` commit. The working-tree
  comparison now waits no longer than what is left of `--timeout-ms` instead
  of up to a fixed minute, and a comparison that runs out of time is recorded
  as `worktree_head_unverified`. A `--head` that never resolved to a commit id
  is recorded the same way, in the receipt and the guidance warnings. A
  receipt that ends as `failed` or `limited_timeout` before the comparison
  found a match has a `null` `reusable_cache_identity`, which the gate,
  `ripr pr-ledger record` and the PR summary comment already read as not
  verified. RIPR-SPEC-0012 now says that edits inside a submodule are not
  compared, and that the workflow which checks out the head commit is the one
  `ripr init --ci github` generates (#19107).
