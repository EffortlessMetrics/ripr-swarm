<!-- section: Fixed -->
- TypeScript preview: a change that no input of its tests can show no longer
  reads `exposed` because an unrelated test loads the same index file. A test
  that takes other names from an index which copies the module onto one object,
  a script that loads a build without naming the function, and a quoted `"."`
  are no longer read as another use (#21242).
