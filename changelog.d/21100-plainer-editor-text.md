<!-- section: Changed -->
- Editor notices name the VS Code command `ripr: Refresh Full Analysis` beside
  the `ripr.refresh` id, ask for a server restart after a language is enabled in
  `ripr.toml` only if the notice stays, and drop the empty `Root: <path>` ending (#21100).
- A TypeScript, JavaScript or Python row in the Problems list starts with the
  missing check, so it is visible before the row is cut off. The test to fix is
  listed once under it, with the reason it does not notice the change (#21100).
- `ripr: Show Status` states the saved gap report in words and leaves the
  repair block out when there is no report. The quick fix "Inspect finding:
  copy context packet" is now "Inspect finding: copy details as JSON" (#21100).
