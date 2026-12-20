<!-- section: Fixed -->
- A failed `ripr_refresh` after a good one now marks the retained `snapshot`
  and `scope` (and the `ripr_workspace_status` session `last_completed_snapshot`
  and `scope`) with `stale: true`, `freshness_state: "stale_after_failed_attempt"`,
  `retained_from: "last_good"` and `failed_request_base` (`"default"` when the
  failed request named none); a successful refresh clears it, so the previous
  snapshot no longer reads as the answer to the failed request (#17007).
