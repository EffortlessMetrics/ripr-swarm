<!-- section: Fixed -->
- Python: a parametrize row passed as `f(*args)` is not credited when the row
  would raise `TypeError` at the call (extra positional args, a missing
  required parameter, or a missing required keyword-only parameter) on a fixed
  signature (#21837).