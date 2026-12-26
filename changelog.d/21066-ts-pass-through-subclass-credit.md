<!-- section: Fixed -->
- TypeScript preview: pass-through instance factories now parse the passed
  expression instead of matching text. Inputs that cannot pass `instanceof`
  (literals, object and array literals, arithmetic, resolved constants and
  literal-array loop items) keep credit, as do exact fresh instances and
  subclasses shown to inherit the member unchanged. A resolved object input
  keeps that credit only while its identity is confined to exact aliases,
  pass-through factory outputs, directly observed member projections, direct
  method calls, or established read-only/freezing intrinsics; assigning,
  mutating, or forwarding a member projection fails closed because an
  accessor can return the receiver itself. Escape into any other call,
  construction, assignment, container, return, throw, yield or tagged
  template fails closed without enumerating member-installed intrinsics,
  intrinsically built carriers, or unknown namespace/helper spellings one by
  one. Fresh inline inputs also refuse conservatively when a bound factory
  output in the same environment is written or escapes. Ordinary member
  projections stay precise, but `constructor`, `prototype`, `__proto__` and
  dynamic member projections expose mutable prototype capability and fail
  closed, as does any member projection passed to an unknown call.
  Read-only/freezing intrinsics are trusted only from an exact unshadowed
  `Object`/`Reflect` origin, an exact whole-object alias, or an exact
  statically destructured member; member-installed lookalikes, rewrites,
  namespace-carrier mutations and namespace value escapes remove that trust.
  `Object.getPrototypeOf` is not a safe read because its result exposes the
  mutable prototype object. Runtime imports other than the owner module or
  test runner, including every side-effect import, withhold exact intrinsic
  trust because module evaluation can rewrite intrinsics first. Dynamic-code
  capability (`eval`/`Function`), constructor projections that can be the
  dynamic `Function` constructor, computed string-literal dynamic access such
  as `globalThis["eval"]` or `["constructor"]`, any computed access on a
  global object, or a `with` statement also fails closed because it can
  mutate inputs, prototypes, or intrinsic namespaces outside visible syntax.
  Subclass
  constructors inventory direct member writes through transparent
  parentheses, casts, non-null and satisfies wrappers, and are opaque
  immediately when bare `this` appears outside direct member reads/writes or
  an established statement-level freezing intrinsic, including nested member,
  constructor, prototype and reverse object-identity carrier aliases.
  Overriding subclasses, prototype/object mutation shapes, composed
  expressions that can yield them, unresolved helper/import calls, and
  overridden object constants do not receive credit. File-level pass-through
  input facts are shared across tests, and alias resolution stays
  fixed-point bounded so repeated test-local names do not scan cubically.
  One safe factory call no longer credits an assertion whose own receiver is
  overriding (#21066).
