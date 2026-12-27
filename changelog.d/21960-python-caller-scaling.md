<!-- section: Fixed -->
- `ripr check` runs faster when thousands of tests in one Python file call the
  changed function. Files with many test classes also use less memory because
  the cache stores the module's class list only once (#21960).
