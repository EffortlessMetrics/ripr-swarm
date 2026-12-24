<!-- section: Fixed -->
- Python: a changed parameter default no longer reads `exposed` when every
  related test passes that argument through the imported module or an import
  alias (`lib.clip(text, 3)`); it is `weakly_exposed` and asks for a call
  without the argument. A test that reaches the default another way, such as
  a nested call, a test helper, a fixture or another function that omits the
  argument, keeps its credit (#20448).
