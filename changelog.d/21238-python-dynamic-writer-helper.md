<!-- section: Fixed -->
- Python: a helper is no longer `no_static_path` only because its file mentions
  `setattr`, `__dict__`, `eval` or `sys.modules` somewhere. The tests that call
  the functions that call it are listed again (#21238).
