<!-- section: Fixed -->
- `ripr check` is faster on a large TypeScript repository, with the same
  findings. The search for prototype members that a test's loaded modules
  replace read and resolved shared modules again for every test file; each
  is now read once, on several threads (#20592).
