<!-- section: Fixed -->
- Python: a test whose only check gives the same result for the old and the new
  value (`sorted(f(3)) == [1, 3]`, `len(f(3)) == 2`, another key of a changed
  dictionary) no longer reads as noticing the edit when the value goes through
  a variable first (#23593).
