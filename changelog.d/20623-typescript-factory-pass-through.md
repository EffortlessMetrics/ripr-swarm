<!-- section: Fixed -->
- TypeScript: a method called on the result of a factory that hands an existing
  instance back first (`if (input instanceof Colord) return input;` before
  `return new Colord(input);`), or whose parameter type names the class
  (`input: number | Colord`), now relates to the test instead of reading
  `no_static_path`, as in omgovich/colord. A guard that could return anything
  else, or a class with a subclass in the same file, still refuses (#20623).
