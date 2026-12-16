<!-- section: Fixed -->
- Python: a test is no longer related to a changed function through a helper
  it only wraps in a `lambda` that nothing invokes, through a helper whose
  call of the function sits in an unconsumed generator, or (for a changed
  method) through a helper that calls the method's name on a literal. Those
  changes read `no_static_path` again instead of pointing at a test that
  never runs them. An `async def` test that calls a helper method of its own
  class is now related. (#19530)
