<!-- section: Internal / CI -->
- Add `cargo xtask release-authority verify-workflow` to bind release-event
  verification to actual runner observations and an independently read Actions
  attempt, with exact same-run execution-start ownership and fresh authority
  checks. This source slice is read-only and does not publish or record an
  execution start ([ripr#1646](https://github.com/EffortlessMetrics/ripr/issues/1646)).
