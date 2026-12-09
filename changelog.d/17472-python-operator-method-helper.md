<!-- section: Fixed -->
- Python: a module helper called by a method is now seen as reached by a test that uses an operator of that method's class (`Version(1) < Version(2)` runs `__lt__`, which calls `compare`, which calls `_cmp`). Such a change read `no_static_path` and asked for a new test; it now reads `weakly_exposed`, reach only (#17472).
