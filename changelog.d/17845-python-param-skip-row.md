<!-- section: Fixed -->
- Python: a `pytest.param(..., marks=pytest.mark.skip)` row no longer counts
  as a test input. A change that only the skipped row reaches now reads
  `weakly_exposed` and names the missing input, where it used to read
  `exposed` while the tests passed. The other rows of the table are still
  read, and a table whose every row is skipped reads like a skipped test
  (#17845).
