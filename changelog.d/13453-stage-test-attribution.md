<!-- section: Added -->
- `check --format json` `evidence_stages` rows may carry optional producer-backed
  `tests` attribution when the classifier recorded which related-test assertion
  established reach, observe, or discriminate (#13453).
  On discriminate a test is named only when ripr evaluated its assertion on both
  versions and only the new one passes; otherwise the field is left out.
  `json-terse` does not carry `tests`.
