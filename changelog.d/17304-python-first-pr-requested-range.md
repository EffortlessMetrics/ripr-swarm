<!-- section: Fixed -->
- `ripr first-pr --check-output` publishes a Python repair from a saved
  check, the default ledger or an explicit ledger only when it is current
  for the requested revision range and the named source and test files.
  Before, an empty range such as `HEAD..HEAD` could still return the saved
  `top_gap`; stale saved output now gets the rerun message instead
  (#17304).
