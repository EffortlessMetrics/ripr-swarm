<!-- section: Changed -->
- A finding now has one severity on every surface. Where a configured
  `warning` already read `note` in human output, GitHub annotations, SARIF and
  LSP diagnostics (base-side evidence, unconfirmed test reach, and the other
  cases where the evidence cannot support a test-gap warning), check JSON
  `findings[].severity` and `ripr context` packets now say `note` too.
  A script that filters check JSON on `severity == "warning"` sees fewer
  findings. Configured `off`, `info` and `note`, classification, counts and
  `ripr gate` decisions are unchanged (#17794).
