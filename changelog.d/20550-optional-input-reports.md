<!-- section: Fixed -->
- `ripr gate evaluate` now records the warning for an unreadable `--mutation-calibration` once, and `ripr pr-ledger record` marks a named input it could not read as unavailable (a new `unavailable_inputs` JSON list, warnings and marked Markdown `Receipts:` rows) instead of listing it as supplied or as "not supplied" (#20550).
