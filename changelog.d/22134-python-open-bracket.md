<!-- section: Fixed -->
- `ripr check` no longer runs without end on a Python edit whose changed line
  ends inside an open bracket (`return max(n + 2, 0` with the `)` on the next
  line), or when a pytest `conftest.py` or plugin has an unclosed bracket while
  another conftest filters tests by keyword (#22134).
