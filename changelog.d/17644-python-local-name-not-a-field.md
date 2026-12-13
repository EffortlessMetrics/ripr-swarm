<!-- section: Fixed -->
- Python: a changed `code = 200 if ok else 503` line inside a function or
  method no longer reads `exposed` just because a test asserts some other
  object's `.code` field. The local's name is not something a test can
  observe (#17644). A name declared `global` or `nonlocal` still counts,
  since a test can read it from the module.
