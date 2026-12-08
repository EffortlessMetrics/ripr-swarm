<!-- section: Fixed -->
- Python: the `src/`-layout verify-confidence check now keeps `high` for an f-string path `f'{ROOT}/src'`, a conftest docstring that mentions the path name, and an assignment to the name after a top-level `sys.path` edit. An edit inside a function or `lambda` still reads the whole module (#17321).
