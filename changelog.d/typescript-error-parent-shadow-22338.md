<!-- section: Fixed -->
- TypeScript: a `rejects.toMatchObject` check on a field of a custom error keeps
  its credit when that error extends an imported or locally bound class named
  like a built-in error, instead of reading `weakly_exposed` (#22338).