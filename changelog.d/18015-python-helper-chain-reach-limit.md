<!-- section: Fixed -->
- A Python finding whose only established test link is a helper call chain
  (a test calls `slugify`, which calls a helper that calls the changed
  function, even from a `lambda`) no longer says "Only heuristic Python test
  links were found". It now says that no related test calls the changed
  function directly and that ripr does not grade assertions through a helper
  chain, so no test is named as an observer. The class and the related-test
  rows are unchanged (#18015).
