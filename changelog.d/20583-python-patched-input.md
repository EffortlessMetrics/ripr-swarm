<!-- section: Fixed -->
- Python: a fixture that only replaces `sys.argv`, `sys.platform` or `os.environ`
  with a value no longer reads as a mocked module, unless the changed code
  reads that value (#20583). The limit names the fixture that causes it.
