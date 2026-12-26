<!-- section: Fixed -->
- The `ripr-check` Action no longer fails a default-branch push whose `before`
  commit the remote no longer has (after a force push): it warns and compares
  with the default branch, which reports nothing to check. Any other failed
  fetch still fails the check (#20404).
