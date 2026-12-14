<!-- section: Fixed -->
- The diff report's projection status has an explicit unknown arm:
  `diff_unknown_full_repo_limited` with `downstream_consumable: false` when no
  analysis outcome reached the report, instead of reading complete by
  omission. The published diff schema rejects a run that claims
  `diff_complete` without an outcome, and `analysis_complete` follows the
  actual outcome (#17458).
