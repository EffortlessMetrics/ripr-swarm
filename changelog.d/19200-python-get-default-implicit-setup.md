<!-- section: Fixed -->
- Python: an edit to a `TABLE.get(key, default)` default keeps its `exposed`
  reading when a `conftest.py` fixture or hook, or an autouse fixture in the
  test module, can empty the table before the test runs; ripr no longer
  reports that every observed key is one the table holds there (#19200).
