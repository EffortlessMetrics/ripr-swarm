<!-- section: Fixed -->

- Python: a changed store that a function's return value does not carry (`cache["last"] = n` in a function that returns `n`) no longer reads `exposed` through an exact assertion on that return value. This covers an item or attribute of a parameter, a module-level dict or `global` name, and a local nothing reads. The finding reads `weakly_exposed` and names the stored slot to assert on; a test that reads the slot after the call keeps `exposed` (#17962).
