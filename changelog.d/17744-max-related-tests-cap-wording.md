<!-- section: Fixed -->
- `ripr context --help` and the configuration reference now say that a
  Rust finding keeps at most 8 related-test rows, one per assertion, so
  `--max-related-tests` above 8 returns no more rows there and
  `related_tests_total` carries the full count (#17744).
