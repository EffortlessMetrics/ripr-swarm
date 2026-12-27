<!-- section: Fixed -->
- Python: a test file that patches or sets any attribute no longer loses the
  class it tests because an expected `repr`, an error message or a sentence
  names that class. The tests on such a class read "does not observe the
  changed owner's output" before, though they compare the method's result
  (#22161).
