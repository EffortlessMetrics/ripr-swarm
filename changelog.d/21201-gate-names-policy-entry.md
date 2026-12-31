<!-- section: Fixed -->
- The gate decision now names the policy file, entry, owner and reason behind a
  suppressed finding and keeps its class. It also warns when an acknowledgement
  is past its `review_after` date, when a ledger row names a blocking gap but its
  `seam_id` or `repository` does not match, and when an expired suppression no
  longer applies to a blocked change (#21201).
