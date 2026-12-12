<!-- section: Changed -->
- `ripr check --help` marks `--mode fast` as the same as `draft`, the
  configuration reference says `info` and `note` give the same GitHub
  annotation, SARIF and LSP level (human output and JSON still print the
  configured word), and an unknown-flag suggestion that crosses between
  `--timeout` (seconds) and `--timeout-ms` (milliseconds) names the unit
  (#17369).
