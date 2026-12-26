<!-- section: Fixed -->
- The `ripr-check` Action no longer fails a default-branch push whose `before`
  commit is gone after a force push: it warns and compares with the default
  branch, which reports nothing to check (#20404).
