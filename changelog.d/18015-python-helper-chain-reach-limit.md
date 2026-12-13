<!-- section: Fixed -->
- A Python finding whose related tests all reach the changed function only
  through a helper call chain (a test calls `slugify`, which calls a helper
  that calls the changed function, even from a `lambda`) no longer says "Only
  heuristic Python test links were found". It now says that no related test
  calls the changed function directly, that the tests reach it only through
  helper calls, and that ripr does not grade assertions through that chain, so
  no test is named as an observer. Reach stays weak and a set that also holds a
  name-similarity link keeps the heuristic wording. The class and the
  related-test rows are unchanged (#18015).
