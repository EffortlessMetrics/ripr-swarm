<!-- section: Fixed -->
- Python: a changed comparison operator such as `n <= 1` to `n == 1`, or `level == "minor"` to `level >= "minor"`, no longer reads `exposed` when every test input gives both versions the same answer. The finding now reads `weakly_exposed` and names the side to test, for example `n < 1` (#20411).
