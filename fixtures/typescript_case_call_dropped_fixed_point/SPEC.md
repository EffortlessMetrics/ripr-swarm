# Fixture: typescript_case_call_dropped_fixed_point

Spec: RIPR-SPEC-0243

Additional contract: RIPR-SPEC-0108; #17985.

## Given

The owner returns `s.toLowerCase()`, changed to `s`. The related test asserts
the exact result of `norm("abc")`, an input that is already lower case.

## When

Analyze the committed change in `diff.patch` with the TypeScript-family adapter.

## Then

One `weakly_exposed` finding: the asserted literal call evaluates to the same
value on the old and the new returned expression (rule 18), and an upper-case
probe input separates the two versions.

Separate executed evidence (not a ripr claim): the vitest run on this tree
passes with `s.toLowerCase()` and with `s`.

## Must Not

- Promote an exact assertion on an input the dropped call leaves unchanged.
- Infer a runtime mutation result from static evidence.
