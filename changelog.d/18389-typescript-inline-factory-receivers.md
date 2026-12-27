<!-- section: Fixed -->
- TypeScript: a method called directly on a call of an exported factory of its
  class (`match(1).with(...)`, `match<number>(1)` with `.with(` on the next
  line) now relates exactly as `const m = match(1); m.with(...)` does, through
  the same import, barrel, spy, mock and rebinding gates. A callee that is part
  of a longer name or a member, a call inside a string or comment, and a
  different method called on the factory call stay unrelated (#18389).
