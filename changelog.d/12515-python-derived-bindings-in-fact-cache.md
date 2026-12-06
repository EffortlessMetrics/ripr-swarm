<!-- section: Changed -->
- A warm Python check reads the bindings the derived-expectation pass needs
  from the per-file fact cache instead of parsing every compared test file
  again. The Python file-fact cache schema moves to `33`, so the first run after
  upgrade recomputes it (#12515).
