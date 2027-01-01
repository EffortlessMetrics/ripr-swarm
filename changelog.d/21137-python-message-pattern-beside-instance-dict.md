<!-- section: Fixed -->
- Python: a changed error text no longer reads `exposed` only because another
  class of the module writes an instance `__dict__` (a `__setstate__` doing
  `self.__dict__.update(state)`). The readings that need the builtin
  error class in place (a test pattern that matches neither text, an expected
  class the raise is no instance of) apply again there (#21137).
