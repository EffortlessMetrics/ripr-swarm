<!-- section: Fixed -->
- Python: a bare `pytest.approx(expected)` with a large expected value no
  longer reads `exposed` for an edit that moves a number by less than
  pytest's default tolerance for that value (`+ 1` to `+ 2` under
  `approx(1000001)`). Such an edit now reads unclear, since the tests can
  still pass on it (#17881).
