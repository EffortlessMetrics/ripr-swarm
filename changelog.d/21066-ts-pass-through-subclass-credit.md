<!-- section: Fixed -->
- TypeScript preview: pass-through instance factories now parse the passed
  expression instead of matching text. Inputs that cannot pass `instanceof`
  (literals, object and array literals, arithmetic, resolved constants and
  literal-array loop items) keep credit, as do exact fresh instances and
  subclasses shown to inherit the member unchanged; overriding subclasses,
  prototype/object mutation shapes, and composed expressions that can yield
  them do not, and neither do unresolved helper/import calls or objects
  overridden through an identity alias or member carrier by a direct,
  destructuring-projected (declaration or assignment), dynamically spelled,
  global-object or namespace/member-aliased mutation intrinsic, including one
  installed by member assignment, a statically spread target, or a
  `call`/`apply`/immediate-`bind` invocation.
  Constructors are likewise opaque when
  `this`, or a nested, destructured, or member-assigned value that can carry
  it, reaches an
  unproven call, construction or tagged template; freezing intrinsics keep
  their narrow exception only while neither a freeze-member assignment nor a
  mutation-intrinsic write to their namespace may have rewritten them.
  File-level pass-through input facts are shared across tests,
  and mutation-intrinsic aliases resolve to a fixed point so repeated
  test-local names do not scan cubically. One safe factory call no longer
  credits an assertion whose own receiver is overriding (#21066).
