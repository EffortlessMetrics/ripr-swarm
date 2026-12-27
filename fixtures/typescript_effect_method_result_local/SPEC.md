# Fixture: typescript_effect_method_result_local

Spec: RIPR-SPEC-0243

Additional contract: RIPR-SPEC-0108; #18404 (extends #17392).

## Given

A builder class shaped like ts-pattern's `MatchExpression`: `with(...)`
pushes extra patterns into a local array and returns a fresh instance, and
`exhaustive()` returns the first handler. The change alters only the
`patterns.push(...)` slice bound. An exported factory `match` builds the
class. The only test binds the result of a continued chain to a local once
(`const res = match(1).with(..).with(..).exhaustive()`) and asserts that
local exactly.

## When

Analyze the committed change in `diff.patch` with the TypeScript adapter.

## Then

The side-effect finding is `weakly_exposed`: the local holds a value derived
from `with`'s return value, exactly as the inline
`expect(match(1).with(..).with(..).exhaustive()).toBe('good')` would. A local
bound to a method call's result, on any receiver and through any continued
chain, is not a side channel for the changed effect. Found on ts-pattern
(`src/match.ts:64`, `patterns.push(...args.slice(1, args.length - 1))`), where
both Stryker mutants of the line survive.

The honesty corpus independently rejects promotion to `exposed`, even if
the golden report is regenerated.

## Must Not

- Read a local initialized from a method call of the owner, or a chain
  continued past one, as observing the owner's side effect.
- Infer a runtime mutation result from static evidence.
