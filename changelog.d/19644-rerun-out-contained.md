<!-- section: Fixed -->
- `ripr rerun --out` now judges a relative output path against the resolved root before writing, like `baseline`, `zero status` and `pr-ledger record`, so a committed `.ripr` or `target` link cannot redirect the report outside the repository (#19644).
