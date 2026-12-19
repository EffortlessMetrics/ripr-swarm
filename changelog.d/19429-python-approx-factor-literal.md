<!-- section: Fixed -->
- Python: an edit that changes a multiplier under a bare
  `pytest.approx(expected)` with a large expected value (`* 2` to `* 3`
  under `approx(3000000)`) reads `exposed` again when a test pins the
  result. It had read unclear because the number itself moved by less
  than pytest's default tolerance (#19429).
