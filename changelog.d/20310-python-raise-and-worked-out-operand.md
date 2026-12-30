<!-- section: Fixed -->
- Python: a comparison that guards a `raise`, such as `if value < 0:` made
  `value <= 0`, no longer reads `exposed` when every related test ends the same
  way on both versions, as `pytest.raises(ValueError, match="negative")` around
  `f(-10)` does. The same holds when the function first works its operand out
  with `math.floor`, `math.ceil`, a clamp or `int(text)` (#20310). `x - y > 100` and
  `x > 100 or flag` are covered too: ripr now finds the pair of arguments that
  tells the versions apart. A `raise` with
  a cause, or an exception that ripr cannot tell apart, leaves the class as it was.
