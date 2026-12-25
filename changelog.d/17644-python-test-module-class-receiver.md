<!-- section: Fixed -->
- Python: a method change (such as a view's `get`) no longer reads `exposed`
  because a test calls a same-named method on a plain class the test file
  defines itself (`FakeClient().get("/")`). Such a call is no longer treated
  as a call of the changed method. A test double that could delegate to the
  changed code keeps the relation (#17644).
