<!-- section: Fixed -->
- Python: a method that tests run only on a subclass (`fields.String(...)` runs
  `Field.__init__`) or on an object the module builds for them (`@lru_cache`
  returns the wrapper whose `cache_info()` is checked) lists those tests and
  reads as unclear, instead of as reached by no test (#22647).
