<!-- section: Fixed -->
- Python: a test that passes a list no longer reads as noticing a boundary
  change when the condition compares something computed from it that ripr cannot
  work out, such as `len(items) >= 5` after `items.pop()`, `sum(items) >= 5` or
  `items[0] >= 5`. The finding reads `weakly_exposed` and says so (#20275).
