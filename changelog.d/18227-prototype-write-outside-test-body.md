<!-- section: Fixed -->
- A class method that the related test file replaces on its prototype outside
  the test body (a hook or top-level `Class.prototype.m = ...`, a prototype
  alias, or a call whose first argument is a prototype such as
  `Object.defineProperty`, `Object.assign`, `Reflect.set`, `jest.replaceProperty`
  or an aliased spy, an index write on a prototype, a `constructor` write,
  `Object.setPrototypeOf` or a `__proto__` assignment) no longer reads `exposed`; the
  relation is withheld (#18227). A file that only mentions `prototype` (`Array.prototype.slice.call`)
  alongside `Object.assign({}, o)` or `const [a, b] = x` keeps credit.
  A read-only name bound to a mutator (`const create = Object.assign;
  create(X.prototype, ..)`) also withholds; only `Object.create` and the other
  read-only intrinsics called through their own receiver keep credit (#18322).
  A spy or stub on a different, literally named method
  (`jest.spyOn(X.prototype, 'other')`) withholds only that method, and
  `Object.prototype.hasOwnProperty.call(X.prototype, 'm')` withholds nothing
  (#18840).
