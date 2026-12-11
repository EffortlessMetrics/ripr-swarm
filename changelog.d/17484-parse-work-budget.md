<!-- section: Internal / CI -->
- `RIPR_REPO_EXPOSURE_LATENCY_TRACE` now also prints one end-of-run
  `ripr_work_counts` line with the process's real (memo-missing) Rust,
  TypeScript and Python parses and TypeScript parse workers started, and a
  new per-change test, `cli_smoke::parse_work_budget`, bounds those counts on
  a fixed diff in each language, so a change that reparses per probe or starts
  a parse worker per parse fails in the same PR instead of in a nightly lane
  (#17484).
