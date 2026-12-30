<!-- section: Fixed -->
- `ripr check` now credits Vitest and other TypeScript boundary tests that call
  an owner with a signed integer literal input matching the comparison operand,
  such as `below(-1)` against `n < -1` changed to `n <= -1`, and `below(0)`
  against `n < -0`. Non-boundary controls such as `below(-2)` still do not read
  as exposed (#17390).