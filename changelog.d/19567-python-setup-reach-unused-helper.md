<!-- section: Fixed -->
- Python: a helper in the test file that no test calls (a `check_*` function
  or an ordinary method of a test class) no longer makes ripr skip the check
  that a `TABLE.get(key, default)` default is never reached; the finding
  reads `weakly_exposed` again (#19567).
