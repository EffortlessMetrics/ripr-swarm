<!-- section: Changed -->
- GitHub annotations and SARIF results now use the same severity the terminal
  report prints: a `weakly_exposed` or `reachable_unrevealed` finding whose
  test link ripr could not confirm, or base-side evidence, is a `notice`
  annotation and a SARIF `note` result instead of a `warning`, so a pull
  request no longer shows an analyzer limit as a test-gap warning. A finding
  with an established test path keeps its configured `warning`, and JSON
  `severity` still reports the configured value (#17756).
