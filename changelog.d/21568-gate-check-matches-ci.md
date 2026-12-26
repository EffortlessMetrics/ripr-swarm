<!-- section: Fixed -->
- The gate no longer drops every decision when part of a change could not be
  judged, and `ripr gate check` now gives the answer generated CI gives. A file
  in a language ripr does not analyze, or a preview language that is not
  enabled, is a warning (CI used to return `config_error`; `gate check` used to
  read `pass`). A file in an enabled language that could not be analyzed is a
  warning and blocks `calibrated-gate`; `acknowledgeable` and `baseline-check`
  stay `advisory` for it. An unusable analysis (unsupported input, oversized
  diff) is `config_error` locally too. `gate check` now runs `ripr check`
  first, writes `<guidance>.check.json` and, for preview-only changes,
  `<guidance>.gap-ledger.json` and `.md`, refuses to overwrite a gate input or a
  file ripr did not write, renders preview-only changes from the gap ledger,
  and refuses a `--head` whose diff is not the checked-out one (#21568).
