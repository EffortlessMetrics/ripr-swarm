<!-- section: Internal / CI -->
- In the VS Code extension, Start Current Repair opens the related test
  through its own controller instead of the global command. Its tests no
  longer depend on whether the installed extension's analysis is up to date
  at that moment, which made two of them fail now and then (#23067).
