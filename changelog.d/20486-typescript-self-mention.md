<!-- section: Fixed -->
- A TypeScript function that only passes itself to Angular's
  `assertInInjectionContext(..)`, or returns a function declared under its own
  name, is no longer read as recursive. The finding names the missing boundary
  input instead. (#20486)
