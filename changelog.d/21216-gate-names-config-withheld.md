<!-- section: Fixed -->
- `ripr gate check` no longer reads `pass` when the change hides its own gap
  through `ripr.toml`. The decision names each changed gap that severity
  settings switched off and each changed file that `generated_file_patterns`
  left out, and it warns when the range changes `ripr.toml` itself. These read
  `advisory` and never block, so the exit code stays 0 (#21216).
