<!-- section: Fixed -->
- Python: a fixture or test that only replaces `sys.argv`, `sys.platform` or
  `os.environ` with a value no longer reads as a mocked module, unless the
  changed code reads that value (#20583).
