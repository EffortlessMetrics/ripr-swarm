<!-- section: Fixed -->
- Python: changing `names[0]` to `names[-1]` directly under `if len(names) == 1:` no longer reads `exposed`. Both read the only element of the list, so a test passes on both versions; the finding now reads `weakly_exposed` and asks for no test. This applies to a list that the function builds itself; another length, a parameter or a dict keeps the previous reading (#20916).
