<!-- section: Fixed -->
- Python: the run-the-existing-test advice for a membership check on the changed
  function's result now also applies when the test imports the function under
  another name (`from pkg.keys import typedkey as key`). A function with the same
  name from a different module no longer counts as the changed one (#17435).
