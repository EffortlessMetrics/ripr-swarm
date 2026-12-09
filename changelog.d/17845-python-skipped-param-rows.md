<!-- section: Fixed -->
- Python: a `pytest.param(..., marks=pytest.mark.skip)` or condition-free `xfail` row no longer counts as an input the test runs. The other rows of the table are still read, so a change that only the skipped row reaches now reads as a gap instead of `exposed`. Rows with a `skipif`/`xfail` condition or another mark stay unread, as before (#17845).
