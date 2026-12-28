<!-- section: Fixed -->
- When a Python validator's first guard changes its numeric threshold,
  ripr keeps the missing input beside an unresolved `is None` assertion
  if one version raises, the other returns normally and no related call
  already distinguishes the two guards (#21964).
