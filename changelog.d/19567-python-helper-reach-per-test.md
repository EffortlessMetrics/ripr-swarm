<!-- section: Fixed -->
- Python: a `check_*`/`assert_*`/`verify_*` function or an ordinary method of
  a test class no longer switches off the closed-test readings (missing
  input, call chain, constant arithmetic, property and field reads and their
  siblings) for every test in the file. They now step aside only for a test
  that can name something its own file defines (#19567).
