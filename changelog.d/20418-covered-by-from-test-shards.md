<!-- section: Internal / CI -->
- The hosted gates job no longer builds the `ripr` and `xtask` test programs only
  to list their tests. The test shards' verifier checks the `covered_by` test
  selectors against the tests that ran (#20418).
