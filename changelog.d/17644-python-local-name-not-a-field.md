<!-- section: Fixed -->
- Python: a changed `code = 200 if ok else 503` line inside a function or
  method no longer reads `exposed` just because a test asserts some other
  object's `.code` field. The local's name is not something a test can
  observe (#17644). A name declared `global` still counts when a test
  reads it through a module it imports (`app.status.code`), but not through
  another object's `.code` field or a local that reuses the module's name.
