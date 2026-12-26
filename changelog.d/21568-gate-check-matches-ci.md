<!-- section: Fixed -->
- The gate no longer drops every decision when part of a change could not be
  judged, and `ripr gate check` now gives the answer generated CI gives. A file
  left out by design or configuration (no adapter, language not enabled,
  generated or vendored, a configured pattern) is a warning that names it; a
  limit on unchanged files is a warning too. A changed file in an enabled
  language that could not be analyzed now blocks `acknowledgeable`,
  `baseline-check` and `calibrated-gate` (exit 3; the waiver label lifts it in
  `acknowledgeable`), where `gate check` used to report `advisory` or `pass`.
  An unusable analysis (unsupported input, oversized diff) is `config_error`
  locally too. These warnings are printed on stderr. Check JSON reports
  generated-file skips with recovery `verify_separately` and dependency or
  unchanged-file limits at stage `analysis_pipeline`, and incomplete
  review-comments reports carry `diff_paths`. `gate check` runs `ripr check`
  first, writes `<guidance>.check.json` and, for preview-only changes,
  `<guidance>.gap-ledger.json` and `.md`, refuses to overwrite a gate input or a
  file ripr did not write, and refuses a `--head` whose diff is not the
  checked-out one (#21568).
