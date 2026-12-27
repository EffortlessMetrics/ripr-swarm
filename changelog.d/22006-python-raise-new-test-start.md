<!-- section: Added -->
- Editing the type or message of a `raise` in a Python function can now start a
  guided repair when no test checks it (methods do not yet). `ripr check` asks
  for a new test beside a related one, with the exact
  `pytest.raises(..., match=...)` to write, and prints the `ripr agent repair`
  command. It starts only where the old code raised something that check would
  not accept, and where ripr can read every use of the function in Python code
  and none checks the raise (#22006).
