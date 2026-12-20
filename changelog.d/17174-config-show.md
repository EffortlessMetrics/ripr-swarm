<!-- section: Added -->
- `ripr config show [--root PATH] [--json]` prints the effective configuration
  for a root: the governing `ripr.toml` or built-in defaults, the active
  languages and whether each came from `ripr.toml` or detection, and the
  analysis, oracle, severity, LSP, report and suppression settings a check run
  there would use (#17174).
