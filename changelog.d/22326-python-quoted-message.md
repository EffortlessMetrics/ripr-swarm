<!-- section: Fixed -->
- Python: a `pytest.raises(..., match=...)` check no longer counts as testing a
  reversed comparison when the side that holds no `raise` can raise the same
  text through `int(message)`, `float(message)` or `table[key]` (#22326).
