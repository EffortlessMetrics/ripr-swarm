<!-- section: Fixed -->
- `ripr check --format missed-txt` prints a `# ripr: nothing analyzed: ...`
  comment line, worded like the `github` warning, when a run had no analysis
  scope (an empty diff, no changes) or examined no changed source (a
  docs-only diff). It used to print zero bytes, the same output as a fully
  analyzed run with no gaps (#17736).
