<!-- section: Fixed -->
- Python: a test that asserts through a helper of its own file, such as
  `verify(0, False)` over `out = total(size)` and `assert out == want`, is now
  read as the assert it runs. Helpers with a saved result, default or keyword
  arguments, lists and other values as arguments, and helper methods called on
  `self` read `no_static_path` before, although the test fails on the edit
  (#21506).
