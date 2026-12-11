<!-- section: Fixed -->
- `ripr check` no longer calls a private function's name ambiguous because a
  test helper under `tests/` shares it. A helper in an integration-test file
  is a different function that the private `src/` function cannot be, so the
  finding now reports what the tests reach instead of "not a unique function".
  When two production functions really share a name, the message lists both
  `path:line` definitions and suggests calling the function by its full path or
  renaming one, instead of "Disambiguate the function" (#18829).
