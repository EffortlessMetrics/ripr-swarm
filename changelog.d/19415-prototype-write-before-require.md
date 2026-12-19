<!-- section: Fixed -->
- TypeScript preview: a prototype write in a loaded module is now counted when
  it sits above the `require` that binds the class in source order, for
  example in a helper declared before the function that loads the class
  (#19415).
