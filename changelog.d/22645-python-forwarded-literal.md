<!-- section: Fixed -->
- Python: a test of `def g(x): return f(x, 3)` now counts as a test of `f` with
  the input `3`, so a new condition such as `if limit > 2:` in `f` no longer asks
  for an input that the test already gives (#22645).
