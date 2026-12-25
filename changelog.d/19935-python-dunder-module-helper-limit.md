<!-- section: Fixed -->
- Python: a module function with no related test, reached only through a
  dunder method such as `__add__` or `__eq__`, now reads `static_unknown`
  with the `dynamic_dispatch` limit instead of `no_static_path` when a test
  asserts through syntax that runs that dunder, such as an operator on a
  factory function's result (#19921, #19935).
