<!-- section: Fixed -->
- Python: a test no longer reads as `exposed` for an operator edit in a
  conditional expression just because its assertion spells a builtin that
  appears on the changed line, such as `str` in `Regex(str("foo"))`. The finding
  now reads `weakly_exposed` (#19068).
