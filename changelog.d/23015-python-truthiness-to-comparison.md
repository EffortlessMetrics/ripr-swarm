<!-- section: Fixed -->
- Python: changing `if not total:` to `if total <= 0:` no longer reads `exposed`
  when the tests pass only `0` and positive numbers, which take the same branch
  with both conditions (#23015).
