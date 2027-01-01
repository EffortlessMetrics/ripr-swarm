<!-- section: Fixed -->
- Python: a changed value that a function stores under an `if`, `try` or
  `finally` (`CACHE["last"] = n`), or into a local nothing reads there, no longer
  reads as noticed when the tests check only the function's result (#23208).
