<!-- section: Added -->
- A changed Python `raise` that no test checks now gets a guided repair. `ripr
  check` asks for a new test beside a related one, with the exact
  `pytest.raises(..., match=...)` to write, and prints the `ripr agent repair`
  command. It starts only where that test would fail on the old code and pass
  on the new one, and where ripr can read every use of the function in Python
  code and none may already check the raise
  (#22006).
