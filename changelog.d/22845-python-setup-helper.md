<!-- section: Fixed -->
- Python: a test no longer reads `exposed` when its `setUp`, a fixture or a
  module setup hook calls a helper of the same file that replaces the changed
  function, skips the test, or replaces the assertion with a function that
  compares nothing (#22845). A `setUp` inherited from a class of the same file
  is read as well. Helpers that only store values, or that patch something other
  than the changed function, keep the credit.
