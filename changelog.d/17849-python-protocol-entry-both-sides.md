<!-- section: Fixed -->
- Python: `assert hash(v) == hash(Ver("1.0"))` no longer reads `exposed` for
  a change to `Ver.__hash__`. Both sides run the changed method, so the test
  cannot notice a uniform change, and the finding now reads `weakly_exposed`
  with a relational check. The same holds for `len`, `str`, `repr`, `bool`,
  `iter`, `next` and `reversed`. An expectation that does not build the class,
  such as `hash(("1", "0"))`, keeps its credit (#17849).
