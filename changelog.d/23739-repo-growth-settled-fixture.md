<!-- section: Internal / CI -->
- The repo-growth guard test no longer fails by chance: its fixture files are
  a minute old, so Git does not read them again in some runs and not in
  others (#23739).
