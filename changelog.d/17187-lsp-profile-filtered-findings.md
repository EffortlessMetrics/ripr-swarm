<!-- section: Changed -->
- When a completed editor refresh hides findings because the actionable
  diagnostic profile publishes only repair-ready findings, the language
  server now logs once how many were hidden and how to see them (set
  `ripr.diagnosticProfile`, or `[lsp]` `diagnostic_profile`, to `full`).
  It stays silent for an incomplete run or when nothing was hidden, and
  does not repeat the message until the count changes (#17187).
