<!-- section: Fixed -->
- Python: a new or changed `return self.spec + "!"` no longer reads `exposed`
  when a test only checks `box.spec` and calls the method without checking what
  it returns (#22887).
