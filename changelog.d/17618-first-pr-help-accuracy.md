<!-- section: Docs -->
- `ripr first-pr --help` now says that `--check-output` turns only Python,
  TypeScript, Perl and output-text findings into gap records, states that
  `--run-chain` writes the repo-exposure report on Rust roots, and no longer
  glosses "no actionable gap" as "nothing to fix was found": `ripr check` may
  still list findings to inspect (#17618, #16230).
