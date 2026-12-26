<!-- section: Fixed -->
- Python preview also reports unknown infection, instead of `exposed`, for
  the loop selector seeded with `best = -inf` (or `inf` with `<`) from one
  plain `from math import inf` that nothing rebinds, and for a recognised
  seed line with a trailing `#` comment, when the related tests pin literal
  results only (#12954, #20140).
