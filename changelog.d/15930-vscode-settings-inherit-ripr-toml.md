<!-- section: Changed -->
- The VS Code settings `ripr.check.mode`, `ripr.includeUnchangedTests`,
  `ripr.seamDiagnostics` and `ripr.diagnosticProfile` now default to
  `inherit`, which uses the `ripr.toml` value. Picking any concrete value in
  the Settings editor, including `draft`, `true` or `actionable`, now saves it
  and overrides `ripr.toml`; before, picking the value marked default removed
  the setting and analysis kept the `ripr.toml` value. Existing values in
  `settings.json` keep their meaning (#15930).
