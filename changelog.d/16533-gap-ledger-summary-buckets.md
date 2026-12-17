<!-- section: Fixed -->
- `ripr reports gap-ledger` summary buckets now count every record exactly
  once. A missing-artifact record is no longer also counted as unknown, a
  `needs_human_design` record is no longer dropped, and the new
  `summary.unknown_total` (also in the Markdown Summary line) holds the
  residual, so repairable, static limitation, no action, missing artifact and
  unknown always sum to `records_total`. Saved ledgers without `unknown_total`
  still read (#16533).
