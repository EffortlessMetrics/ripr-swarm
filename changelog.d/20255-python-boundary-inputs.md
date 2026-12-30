<!-- section: Fixed -->
- Python: a test at the exact boundary now clears the finding when the changed
  condition measures a list (`len(items) > 5`, also through a copy such as
  `[str(x) for x in items]`) or compares a parameter the function reassigns only
  afterwards (`if value <= floor: value = floor`). A test away from that
  boundary no longer reads as noticing the change, and the finding names the
  missing length (#20255).
