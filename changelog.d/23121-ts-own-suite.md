<!-- section: Fixed -->
- When a TypeScript function is tested only through its callers, RIPR now names
  the test file of the changed module also when that file imports through the
  package. It named an unrelated test that took a shorter way. (#23121)
