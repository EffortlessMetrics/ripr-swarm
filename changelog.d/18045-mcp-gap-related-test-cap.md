<!-- section: Fixed -->
- `ripr_get_gap` no longer refuses a gap on a heavily tested Python owner as
  `result_too_large`: the document keeps the first eight related tests, as
  check JSON does, drops only the per-test evidence lines of the tests it
  omits, and counts them in `evidence_omitted` (python-slugify: 166 KB
  refused, now 16 KB served) (#18045).
