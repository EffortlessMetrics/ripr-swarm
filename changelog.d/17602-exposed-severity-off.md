<!-- section: Changed -->
- `severity.findings.exposed` now accepts `off`, at the top level and in
  `[[overrides]]`. Exposed findings are positive evidence, so a repository
  can keep them out of SARIF results (no code-scanning `note` alert for each),
  GitHub annotations, `missed-txt` and LSP diagnostics. Human output, JSON
  and `ripr context` still list them with `severity` `off`. Every other
  finding class still refuses `off`; the default stays `info` (#17602).
