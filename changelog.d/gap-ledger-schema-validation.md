<!-- section: Fixed -->
- Gap-decision ledger readers now reject a stamped ledger whose
  `schema_version` is missing or unsupported instead of silently treating it as
  the current `0.1` record format. `first-pr --gap-ledger` blocks, `pr-summary`
  projects no numbers from it, and `reports gap-ledger --records` no longer
  copies metadata from the rejected envelope into its blocked replacement
  (#16512).
