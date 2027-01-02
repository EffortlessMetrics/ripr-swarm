<!-- section: Fixed -->
- Python: a changed argument no longer reads as noticed when the test's mock,
  which ignores it, is declared with a type, set up through a second name, held
  by a `SimpleNamespace` under its name, or passed to a function that starts
  with a default such as `c = c or DEFAULT` (#23350).
