<!-- section: Internal / CI -->
- The hosted admission now proves that a pull request's merge preview names a
  commit on the base branch instead of demanding that the preview's first
  parent equal the live base branch tip. GitHub does not re-mint a merge
  preview when the base branch moves, so every qualification request whose
  head predated the newest landing was refused ("PR preview parents do not
  match the destination pinned at admission start and the requested head"),
  and clearing it required a fresh push, a fresh review and a fresh
  qualification run (#17147).
