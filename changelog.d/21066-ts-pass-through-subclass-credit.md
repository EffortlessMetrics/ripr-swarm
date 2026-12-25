<!-- section: Fixed -->
- TypeScript preview: pass-through instance factories now parse the passed
  expression instead of matching text. Inputs that cannot pass `instanceof`
  (literals, object and array literals, arithmetic, resolved constants and
  literal-array loop items) keep credit, as do exact fresh instances and
  subclasses shown to inherit the member unchanged; overriding subclasses,
  prototype/object mutation shapes, and composed expressions that can yield
  them do not, and neither do unresolved helper/import calls or objects
  overridden through an identity alias by a direct, destructured or
  namespace-aliased mutation intrinsic. One safe factory call no longer
  credits an assertion whose own receiver is overriding (#21066).
