<!-- section: Fixed -->
- Python: a changed line below an earlier `return` no longer reads `exposed`
  when the test input does not get past it. This covers a one-line
  `if xs: return ...`, a `for` or `match` arm that returns, an `except` that
  catches an unconditional `raise`, and a plain `return` above the line
  (#20142).
