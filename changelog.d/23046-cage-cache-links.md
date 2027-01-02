<!-- section: Fixed -->
- During a Python repair, a symbolic link or an executable file named like a
  test cache file (for example `.pytest_cache/x` or `htmlcov/run`) is now
  reported as an edit. Before, ripr left it out by its name alone (#23046).
