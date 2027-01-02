<!-- section: Fixed -->
- Python: a method under `@override` or `@final` taken from the project's own
  compatibility module (`from ._compat import override`, which imports it from
  `typing` or `typing_extensions` or falls back to a function that returns its
  argument) is read as if it had no decorator, instead of `static_unknown`
  with `decorator_indirection` (#21883).
