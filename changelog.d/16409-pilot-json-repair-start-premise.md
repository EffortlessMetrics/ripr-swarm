<!-- section: Fixed -->
- `ripr pilot --format json` and the saved `pilot-summary.json` no longer give
  a runnable `next.repair_command` when that repair start would refuse because
  tracked production files, or the selected inline test target, are
  uncommitted. `next.repair_command` is then `null`. A new
  `next.repair_start_premise` object gives the `state`: `clean`,
  `commit_required`, `start_withheld`, `premise_unknown` or `not_observed`. For
  `commit_required` it also lists the files, the shared
  `git -C <root> --literal-pathspecs commit ...` command and the withheld
  start. The terminal, the Markdown summary and the JSON now read one
  observation of the premise, and a premise that could not be read is never
  reported as clean. Clean, no-route and timeout summaries keep their start
  and fields; the schema version stays `0.4` (#16409).
