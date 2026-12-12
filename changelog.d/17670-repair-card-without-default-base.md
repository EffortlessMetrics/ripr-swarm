<!-- section: Fixed -->
- `ripr repair <seam>` no longer exits 3 after starting the attempt when no
  default base branch resolves (for example a `trunk` branch with no
  `origin/HEAD`). The handoff card now prints without a changed-line
  witness, and `ripr repair --base <ref>` passes that base to the card
  and to the card's `ripr explain` and `ripr check` detail commands
  (#17670).
