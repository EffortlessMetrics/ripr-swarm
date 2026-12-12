<!-- section: Changed -->
- Editor diagnostics now use the same severity as the terminal report, GitHub
  annotations and SARIF: a `weakly_exposed` or `reachable_unrevealed` finding
  whose test link ripr could not confirm, or base-side evidence, is an
  Information diagnostic instead of a Warning. A finding with an established
  test path keeps its configured `warning` (#17756).
