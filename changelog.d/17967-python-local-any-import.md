<!-- section: Fixed -->
- Python: an expected side made only of `unittest.mock.ANY` now reads as a
  weak relational check when the import is conditional at module level
  (`try`/`if`) or local to the test that reads it. Only the scope that binds
  the name once counts; a fallback or later rebinding keeps the exact
  reading (#17967).
