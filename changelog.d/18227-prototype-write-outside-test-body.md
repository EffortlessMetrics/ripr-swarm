<!-- section: Fixed -->
- A class method that the related test file replaces on its prototype outside
  the test body (a hook or top-level `Class.prototype.m = ...`, a prototype
  alias, `Object.defineProperty`, `Object.assign`, `Reflect.set` or an index
  write on a file that mentions `prototype`) no longer reads `exposed`; the
  relation is withheld (#18227).
