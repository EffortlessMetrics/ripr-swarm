<!-- section: Fixed -->
- `ripr plus --repo-exposure-summary` now refuses a refused summary
  (`run_status: "refused"`) instead of composing its zeroed metrics as an
  observed zero. The error names the original cause, its message and its
  repair route (#18304).
