<!-- section: Fixed -->
- Python: when a test asserts a return value and the change is to an exception
  (or the other way round), the report now shows that assertion as not graded
  against the change instead of saying the test "uses no oracle" or holds "no
  exact-value oracle". The repair card suggests adding the missing check and
  names the exception it already knows, `pytest.raises(TypeError)` (#20254).
