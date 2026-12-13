<!-- section: Fixed -->
- Python: when a `conftest.py` fixture or hook, an autouse fixture, or a
  fixture or helper in the test file may change the table before the test
  runs, ripr no longer reports that a `TABLE.get(key, default)` default is
  never reached; the finding stays `exposed` (#19200).
