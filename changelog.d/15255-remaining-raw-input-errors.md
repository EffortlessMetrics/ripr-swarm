<!-- section: Fixed -->
- `ripr rerun --gap-ledger`, `ripr agent verify --before/--after`,
  `ripr policy suppression-health --root`, `ripr check --gap-ledger` and
  every atomic output write (for example `ripr feedback export --out` into a
  path under a file) now say what is wrong in plain words instead of ending
  with a raw `(os error N)` code (#15255).
