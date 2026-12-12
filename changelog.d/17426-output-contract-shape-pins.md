<!-- section: Internal / CI -->
- The output property tests now hold `json` and `json-terse` output to pinned
  shapes for each finding's `related_tests` rows, `canonical_gap`,
  `flow_sinks`, `missing_discriminators[].flow_sink` and `assertion_texts`,
  which the published `check.schema.json` 0.2 still leaves open, and also
  validate `sarif-compact`, `repo-sarif` and `repo-sarif-compact` output
  against the OASIS SARIF 2.1.0 schema (#17426).
