<!-- section: Fixed -->
- TypeScript preview: code that only reads a built-in no longer withholds
  `exposed` from every test of the project. `Object.assign(Object.create(null),
  value)`, a member of `Math` picked by name, `keyof Math`, a comment about "the
  global `parseInt`" and Yarn's own program in `.yarn` read as replacing one
  (#23304).
