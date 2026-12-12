<!-- section: Changed -->
- A finding now has one severity on every surface. A `weakly_exposed` or
  `reachable_unrevealed` finding whose test reach is not established, and a
  base-side finding, already read `note` in human output, GitHub annotations
  and SARIF; check JSON `findings[].severity`, `ripr context` packets and LSP
  finding diagnostics now say `note` for them too instead of `warning`.
  Configured `off`, `info` and `note` are unchanged.
  **Behavior change:** `ripr gate --mode calibrated-gate` blocks only on a
  `warning` severity, so it no longer blocks on these unconfirmed-reach or
  base-side findings; they are reported as advisory (#17794).
