<!-- section: Fixed -->
- Python: a test file whose patches all name their target outright
  (`patch("time.sleep")`) no longer loses the class it tests because an
  expected `repr` or an error message names that class. The tests on such a
  class read "does not observe the changed owner's output" before, though they
  compare the method's result (#22161).
