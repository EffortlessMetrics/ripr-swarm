<!-- section: Fixed -->
- Python: a function nested inside a method no longer reads as `exposed`
  because a test calls a module-level function that has the method's name.
  Reach through the enclosing function now matches a bare parent name only when
  the parent is a module-level function (#19074).
