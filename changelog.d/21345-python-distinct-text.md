<!-- section: Fixed -->
- Python: a changed `return "..."` or `raise Error("...")` text, or a
  `message = "..."` right above the `raise` that uses it, now reads
  `exposed` when a test requires that exact text, with `==`, `in`,
  `pytest.raises(..., match=)` or the `unittest` forms of these, even when the
  test reaches the line through several other functions, or only through a
  command line. The text must stand nowhere else in the project (#21345,
  #21431).
