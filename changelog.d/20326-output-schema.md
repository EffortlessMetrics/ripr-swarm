<!-- section: Docs -->
- The published repo-exposure schema and `docs/OUTPUT_SCHEMA.md` now declare the
  optional `portable_workspace_identity` field that `repo-exposure-json` output
  can carry, so validating real output against the schema no longer fails on it.
  `docs/OUTPUT_SCHEMA.md` also documents the `ripr receipt write` and
  `receipt check` JSON and the `expected_transition` and `receipt_ref` members of
  `canonical_next_action`, and its samples and mode list match current output
  (#20326)
