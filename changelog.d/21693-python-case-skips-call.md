<!-- section: Fixed -->
- Python: a parametrize case no longer counts as an input when its own values
  keep the call from running. With `if enabled:` around the call, the case
  `(False, 100, 5)` passes nothing, so a changed `total > 100` reads
  `weakly_exposed` and names `total == 100` unless another case or test makes
  that call. An early `return` or `pytest.skip`, `else`, `while` and a test
  local set once to a literal are read the same way. A condition ripr cannot
  evaluate keeps the credit. A case that makes the call but skips every
  assertion is no input either, unless the test or the function may still fail
  for it, by a helper call or a `raise` for example (#21693).
