<!-- section: Fixed -->
- Python: a module that only reads `bool` inside a comprehension, generator,
  `lambda`, `for` iterable, comparison or `case bool():` no longer turns off
  the `bool(...)` operand-activation rule for the whole file (#22118).