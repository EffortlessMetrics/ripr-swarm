<!-- section: Fixed -->
- VS Code: `ripr.check.mode`, `ripr.includeUnchangedTests`,
  `ripr.seamDiagnostics` and `ripr.diagnosticProfile` default to `inherit`,
  which uses `ripr.toml`. The Settings editor can now hold any concrete
  choice, including the one equal to ripr's built-in default, against an
  opposing `ripr.toml` value. It used to drop that choice as a reset while
  still showing it. `true` and `false` in `settings.json` keep their meaning
  (#15930).
