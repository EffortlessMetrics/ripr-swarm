<!-- section: Fixed -->
- Python: a test that imports a function from a module named like a test file
  (`pkg/names_end_in_test.py`) is no longer listed as a test of a function with
  the same name in another module (#20405). A helper that may run that function
  (`return Client().post("/quote", total)`) still counts as its test.
