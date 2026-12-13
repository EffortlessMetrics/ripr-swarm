<!-- section: Fixed -->
- Python: a parameter replaced by a `with ... as name, ...:` item, a `case`
  capture or an `async for` target before a guard is no longer treated as
  still holding the value the test passed, so a test that does enter the
  guarded branch is not reported as missing it (#19502).
