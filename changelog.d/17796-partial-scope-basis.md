<!-- section: Changed -->
- On a bounded partial run, `ripr check --json` now writes
  `analysis_scope.basis: "partial_diff_budget"` instead of
  `"rust_partial_diff_budget"`, which it printed even when only Python or
  TypeScript changed. The partial-scope `analysis_scope` fields are now
  documented in the output schema reference (#17796).
