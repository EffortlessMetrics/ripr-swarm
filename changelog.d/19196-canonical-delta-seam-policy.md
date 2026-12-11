<!-- section: Fixed -->
- `ripr pr-evidence --canonical-delta` now analyzes both snapshots with the
  seam caps removed, the policy the source-repository comparison already used.
  `RIPR_REPO_EXPOSURE_SEAM_LIMIT` or `RIPR_PILOT_SEAM_BUDGET` in the caller's
  environment, or the built-in caps on a large workspace, could make the
  installed comparison cover fewer seams (#19196).
