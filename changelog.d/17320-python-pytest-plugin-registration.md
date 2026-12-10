<!-- section: Fixed -->
- Python: a `conftest.py` that registers plugins through
  `globals()['pytest_plugins'] = ...`,
  `setattr(sys.modules[__name__], 'pytest_plugins', ...)` or
  `sys.modules[__name__].__dict__['pytest_plugins'] = ...` now lowers the
  pytest verify command's confidence to `medium` when nothing confirms the
  `src/` package is importable, as a plain `pytest_plugins = ...` already
  did (#17320).
