<!-- section: Fixed -->
- Python: adding a name to `__all__` is no longer reported as an untested
  change, so a new function without a test is the headline instead of its
  export line. Removing or renaming a listed name is still reported (#20256).
