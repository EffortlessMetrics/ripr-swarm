<!-- section: Fixed -->
- Python: a weakly exposed boundary finding no longer tells a test to add the
  boundary input when the changed function calls a method on another object
  (`registry.retry(cls, qty)`, a classmethod's `type(cls).retry(..)`). That
  call may call the function back with inputs the test never names (#19501).
