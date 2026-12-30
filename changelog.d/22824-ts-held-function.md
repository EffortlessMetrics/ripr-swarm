<!-- section: Fixed -->
- TypeScript preview: an exact assertion that passes on both versions of an edit
  no longer reads `exposed` when the changed function is a member of an object
  constant, a member of what a factory returns, or a returned function (#22824).
