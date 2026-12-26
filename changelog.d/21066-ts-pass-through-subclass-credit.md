<!-- section: Fixed -->
- TypeScript preview: pass-through instance factories now parse the passed
  expression instead of matching text. Inputs that cannot pass `instanceof`
  (literals, object and array literals, arithmetic, resolved constants and
  literal-array loop items) keep credit, as do exact fresh instances and
  subclasses shown to inherit the member unchanged. A resolved object input
  keeps that credit only while every use of it is confined to exact aliases
  and pass-through factory inputs. Member projections and method calls on the
  input are effectful rather than passive observations: accessors and methods
  can mutate the receiver, so `q.foo`, `q.foo()` and `expect(q.foo)` all fail
  closed. The single member exception is the oracle's direct asserted-method
  call on the factory output (`expect(c.isBig())`); any other output member
  read, write or escape fails closed. Any other input use, including a bare
  `expect(q)`, identity comparison, implicit conversion, non-factory call,
  construction, assignment, container, return, throw, yield or template, also
  fails closed. There is no trusted read-only/freezing
  intrinsic exception: `Object.freeze`, `Object.seal`,
  `Object.preventExtensions`, `Object.keys` and `Reflect.*` receive no
  carve-out, so owner-module initialization, re-exported or dynamically
  imported patch modules, and reflective `Function`-constructor extraction
  cannot reopen a trusted-freeze path. Fresh inline inputs refuse
  conservatively when a bound factory output in the same environment is
  written or escapes. `constructor`, `prototype`, `__proto__` and dynamic
  member projections expose mutable prototype capability and fail closed.
  Dynamic-code capability (`eval`/`Function`), constructor projections that
  can be the dynamic `Function` constructor, computed string-literal dynamic
  access such as `globalThis["eval"]` or `["constructor"]`, any computed
  access on a global object, or a `with` statement also fails closed because
  it can mutate inputs or prototypes outside visible syntax. Subclass class
  code is opaque when `this` appears outside a direct static field write;
  member reads, method calls and `Object.freeze(this)` have no exception.
  Direct writes are inventoried through transparent parentheses, casts,
  non-null and satisfies wrappers. Overriding subclasses, prototype/object
  mutation shapes, composed expressions that can yield them, unresolved
  helper/import calls, and overridden object constants do not receive credit.
  File-level pass-through input facts are shared across tests, and alias
  resolution stays fixed-point bounded so repeated test-local names do not
  scan cubically. One safe factory call no longer credits an assertion whose
  own receiver is overriding (#21066).
