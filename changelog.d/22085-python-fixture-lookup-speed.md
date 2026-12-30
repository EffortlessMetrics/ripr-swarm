<!-- section: Fixed -->
- Python: `ripr check` no longer searches a scope's fixtures again for every
  test, which was slow in test modules that define the same fixture name many
  times (#22085).
