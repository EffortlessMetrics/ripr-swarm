<!-- section: Fixed -->
- Gap-decision ledger readers now reject a stamped ledger whose
  `schema_version` is missing or unsupported instead of silently treating it as
  the current `0.1` record format (#16512).
