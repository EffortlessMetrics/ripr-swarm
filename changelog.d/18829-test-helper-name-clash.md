<!-- section: Fixed -->
- `ripr check` no longer calls a private function's name ambiguous because a
  test helper under `tests/` shares it. A helper in an integration-test file
  is a different function that the private `src/` function cannot be, so the
  finding now reports what the tests reach instead of "not a unique function".
  For the issue's shape that is `no_static_path` (a test may reach this change
  through a call path ripr does not trace), advisory with no repair start.
  When two production functions really share a name, the message lists the
  `path:line` definitions (at most five, then `and N more`) and suggests
  calling the function by its full path or renaming one, instead of
  "Disambiguate the function" (#18829).
