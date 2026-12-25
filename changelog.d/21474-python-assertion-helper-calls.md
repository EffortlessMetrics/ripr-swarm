<!-- section: Fixed -->
- Python: an edit no longer reads `exposed` when the tests reach it only
  through an assertion helper (`check(5, 5)`) and every value they pass gives the
  same result with both versions (#21474). The same holds for a function that
  uses `max(words, key=len)`, `min(values, default=0)` or
  `sorted(rows, reverse=True)` (#21477).
