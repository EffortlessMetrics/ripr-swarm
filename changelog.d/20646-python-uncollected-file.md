<!-- section: Fixed -->
- Python: a test file that no runner collects, such as a mypy-only
  `tests/check_typing.py`, no longer turns a finding into `static_unknown` when
  a collected test also reaches the change (#20646).
