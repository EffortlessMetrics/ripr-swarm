<!-- section: Fixed -->
- TypeScript preview: a changed `const x = options.x ?? <default>` finding now
  reads `exposed` once a related test calls the owner with that option
  provably omitted (no options argument, or an inline object with no such key
  and no spread) and asserts the whole result against a literal with an exact
  matcher, and the owner is a plain (neither `async` nor generator) function
  whose first `return` is a statement of its own (not the body of an `if`,
  `else` or loop, and with its expression on the same line) and either is the
  changed `return options.x ?? <default>;` or returns exactly the changed
  `const` local, `local ? a : b` or `!local ? a : b`, instead of staying
  `weakly_exposed` after the requested test is
  added. An explicit option, options passed as a variable or spread, a
  projection such as `.length`, a truthiness check or a discarded result stay
  `weakly_exposed`. (#19024)
