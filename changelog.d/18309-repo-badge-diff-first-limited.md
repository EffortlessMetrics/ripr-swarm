<!-- section: Fixed -->
- `ripr check --format repo-badge-json` and `repo-badge-shields` no longer
  report a green `0 actionable` pass for a Python-only or TypeScript-only root.
  Repo mode analyzes no seams for those diff-first preview languages, so the
  badge now resolves to the existing `limited` state
  (`run_status: limited_diff_first_preview`), names the language in
  `preview_skipped`, and points to `ripr check` diff mode. A root that also holds
  Rust source keeps its Rust verdict and lists Python in `preview_skipped`
  (#18309). The same gap in `repo-exposure-summary-json` is tracked in #18294.
