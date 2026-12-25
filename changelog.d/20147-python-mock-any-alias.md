<!-- section: Fixed -->
- Python: an equality against a module-level alias of `unittest.mock.ANY`
  (`anything = mock.ANY`), or a list or dict of only that wildcard that the
  file does nothing with but compare, is now a weak check and no longer reads
  `exposed` (#17967, #20147).
