<!-- section: Fixed -->
- Python: a changed dunder method (`__getitem__`, `__ior__`, ...) whose tests
  build the instance through a method called on the class
  (`Parts.parse("1.2.3")[1]`) reads `static_unknown` with the
  `dynamic_dispatch` limit, as tests that build it with `Parts(1, 2, 3)[1]`
  already did. It was a `weakly_exposed` gap from a file-name match that told
  the reader to add a direct call with an exact assertion, which the test
  already has. A test that calls a class method without using the dunder's
  syntax keeps the gap (#17859).
