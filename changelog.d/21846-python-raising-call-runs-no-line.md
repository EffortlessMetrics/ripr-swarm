<!-- section: Fixed -->
- Python: a call that raises before the changed line, such as
  `clamp("a", 5)` under `pytest.raises(TypeError)`, no longer counts as an
  input that runs the line. A value check beside it read `exposed` for a line
  that no test runs (#21846).
