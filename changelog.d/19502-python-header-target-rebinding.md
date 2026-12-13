<!-- section: Fixed -->
- Python: a parameter replaced by a `with ... as name, ...:` item, a
  bracketed `as (name, ...)` target, a `case` capture, an `async for` target
  or a function-local import before a guard is no longer treated as still
  holding the value the test passed, so a test that does enter the guarded
  branch is not reported as missing it (#19502).
