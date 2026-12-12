<!-- section: Fixed -->
- Gap-decision ledger summaries now count canonical `unchanged` receipt
  movement and validate receipt movement vocabulary, so unchanged repair
  receipts are reflected in downstream receipt presence counts instead of
  silently drifting (#16513).
- `ripr pr-summary` reports `receipts_present` as `not_available` when the
  gap ledger's summary lacks either receipt counter or carries an
  overflowing sum, instead of treating a missing counter as zero (#16513).
