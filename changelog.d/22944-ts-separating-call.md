<!-- section: Fixed -->
- TypeScript preview: a test that misses the edit no longer earns `exposed`
  when the code sorts with `a > b ? 1 : -1`, compares with a value of another
  type, or reads a member the test leaves out (#22944).
