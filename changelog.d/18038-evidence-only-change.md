<!-- section: Fixed -->
- `ripr check` no longer reads like an all-clear when only test, bench or
  example Rust code changed. The run carries a new advisory
  `evidence_only_change` disclosure that names the files and their role and
  says to rerun against a base before the production change. Human output
  says "Nothing to check: every changed Rust file in scope is test, bench or
  example code", and the `agent` format now prints a `note=` line for this and
  other complete-run advisory disclosures (such as `verification_only_change`)
  instead of a bare `done=` (#18038).
