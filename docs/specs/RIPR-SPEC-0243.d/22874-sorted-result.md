# RIPR-SPEC-0243 addendum: a result the test sorts itself

**Running both versions (#22874).** `sort` and `reverse` write to their
receiver, so the reader follows them on an array that nothing else can see: one
the expression makes (`[...xs].sort()`), or one a call returns while no scope
around the call holds it (`expect(f(x).sort())`, `f(x).ids.reverse()`). A test
that sorts the result gives equal values for a change of the order alone and
earns no `exposed` for it.

When a scope around the call holds the array (`const xs = ..; f(xs).sort()` with
an `f` that returns `xs`, a constant of the module, an entry of a `Map`), the
reading stops and the other rules decide.

## Implementation Mapping

- `crates/ripr/src/analysis/language/typescript/version_run/interpreter.rs`:
  `is_held` looks for the array in the scopes that were there before the call.
