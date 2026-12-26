<!-- section: Fixed -->
- Python: `assert list(f(x)) == [...]` (or `tuple`, `sorted`, `set`,
  `frozenset`) no longer reads `exposed` for an edit that only changes
  whether `f` returns a list or a tuple. The wrapper hides that change, so
  the finding is `weakly_exposed` (#17642).
