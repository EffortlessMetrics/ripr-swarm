<!-- section: Fixed -->
- TypeScript preview: a changed `const x = options.x ?? <default>` finding now
  reads `exposed` once a related test calls the owner with that option
  provably omitted (no options argument, or an inline object with no such key
  and no spread) and asserts the whole result against a literal with an exact
  matcher, instead of staying `weakly_exposed` after the requested test is
  added. An explicit option, options passed as a variable or spread, a
  projection such as `.length`, a truthiness check or a discarded result stay
  `weakly_exposed`. (#19024)
