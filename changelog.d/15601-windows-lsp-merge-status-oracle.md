<!-- section: Internal / CI -->
- The LSP merge-recovery test checks the decoded inspect command's actual root,
  so Windows path normalization is accepted while a different checkout,
  a mutating command or extra arguments still fail (#15601).
