<!-- section: Fixed -->
- `ripr agent stub --at <file>:<line>` now prefers the seam whose span
  contains the named line over one that merely starts nearest to it. A
  finding's line is the changed line, while a seam's `display_line` is where
  its expression starts, so a predicate written across two lines was never
  selected for a change on its second line: `--at 11 --kind predicate` chose
  the one-line predicate beside it instead of the two-line predicate that
  starts on line 10 (#18472).
