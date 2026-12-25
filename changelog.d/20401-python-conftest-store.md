<!-- section: Fixed -->
- Python: a `conftest.py` that replaces something the changed function cannot
  reach, such as `sqlite3.connect = logging_connect`, no longer turns every
  finding below it into `static_unknown`. When the limit stays, it names the
  conftest line (#20401).
