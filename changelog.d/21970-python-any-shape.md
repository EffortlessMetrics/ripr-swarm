<!-- section: Fixed -->

- Python can credit a direct pytest check such as `assert f(2) == {"a": ANY}`
  when exactly one return shape matches. Repeated and qualified imports of
  `unittest.mock.ANY` keep wildcard-only value checks weak (#21970).
