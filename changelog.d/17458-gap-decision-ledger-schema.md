<!-- section: Added -->
- `ripr reports gap-ledger` and the gap decision ledger `ripr first-pr` writes
  now have a published JSON Schema, `schemas/ripr/gap-decision-ledger.schema.json`.
  It covers the records, repo-exposure and check-output routes and the
  `blocked` form, keeps records off a `blocked` or `no_records` ledger, and ties
  `advisory` and `advisory_with_warnings` to the warning list. A test validates
  real command output against the schema (#17458).
