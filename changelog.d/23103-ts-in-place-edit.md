<!-- section: Fixed -->
- TypeScript preview: a test that misses the edit no longer earns `exposed`
  when the code changes a list where it stands (`out.sort();` to
  `out.reverse();`) or the test prints the value before it checks it (#23103).
