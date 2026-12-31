<!-- section: Fixed -->
- Python: a word in a test's data that is also a local variable of the changed
  function, such as `"idx"` for a changed `if idx == 0:`, no longer counts as
  proof that the test notices the change (#22963).
