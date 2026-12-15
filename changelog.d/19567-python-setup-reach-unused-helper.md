<!-- section: Fixed -->
- Python: the presence of a `check_*` function or an ordinary method of a
  test class in the test file no longer makes ripr skip the check that a
  `TABLE.get(key, default)` default is never reached; the finding reads
  `weakly_exposed`, as it does without them. A test that requests a fixture,
  carries a decorator other than `pytest.mark.parametrize`, mentions a helper
  its file defines, takes parametrize rows ripr cannot read or that name such
  a helper, or sits in a file that wires a helper up outside a function body
  or whose `def` or `class` headers can run code is not read by that check
  (#19567).
