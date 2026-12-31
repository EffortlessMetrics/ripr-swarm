<!-- section: Fixed -->
- Python: a changed `return` with a comment behind it, or with another statement
  on its line, is read like one that stands alone, so `sorted(..)`, `.lower()`
  or a check of another key no longer reads as noticing it (#23555).
