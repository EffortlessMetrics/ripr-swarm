<!-- section: Fixed -->
- Python: a test table that passes each row as `f(*args)` now counts as the
  calls it spells out, so a row with the exact boundary input clears a changed
  condition, and a branch no row enters is no longer called tested (#20516).
