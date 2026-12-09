<!-- section: Changed -->
- A finding now has one severity on every surface. A `weakly_exposed` or
  `reachable_unrevealed` finding whose test reach is not established, and a
  base-side finding, already read `note` in human output; check JSON
  `severity`, `ripr context`, GitHub annotations (`::notice`), SARIF `level`
  and LSP diagnostics now say `note` for them too instead of `warning`.
  Configured `off`, `info` and `note` are unchanged (#17794).
