<!-- section: Fixed -->
- Python: a test that calls the builtin `sum(...)`, `all(...)` or another
  builtin is no longer linked to a module function of the same name that the
  test never imports. A change to that function used to read `exposed` from
  an assertion that only ran the builtin; it now reads `no_static_path`. A
  test that binds the name (`from pkg import sum`, a star import, a local
  rebinding) or calls it through the module (`pkg.sum(...)`) keeps its link
  (#17858).
