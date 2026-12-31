<!-- section: Fixed -->
- Python: changing only a value in `a if n > 3 else b` is no longer reported as a
  moved limit. A test that takes the changed value is credited, and one that
  takes the other value is not, also with `not`, `and`, `len(s) > 3` or a comment
  on the line (#23493).
