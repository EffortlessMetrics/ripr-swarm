<!-- section: Fixed -->

- When a Python validator's first guard changes its numeric threshold,
  ripr keeps the missing boundary input and suggested test even when it
  cannot evaluate an existing `is None` assertion (#21964).
