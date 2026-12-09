# Fixture: typescript_and_to_or_agreeing_rows

Spec: RIPR-SPEC-0243

Additional contract: RIPR-SPEC-0108; #17985.

## Given

The owner returns `a && b`, changed to `a || b`. The related test asserts the
exact result of `ok(true, true)` and `ok(false, false)`, the two rows on which
both operators give the same value.

## When

Analyze the committed change in `diff.patch` with the TypeScript-family adapter.

## Then

One `weakly_exposed` finding: every asserted literal call evaluates to the
same value on the old and the new returned expression (rule 18), and flipping
one flag separates the two versions, so the edit is real and unobserved.

Separate executed evidence (not a ripr claim): the vitest run on this tree
passes with `a && b` and with `a || b`.

## Must Not

- Promote an exact assertion on a row where both operators agree.
- Infer a runtime mutation result from static evidence.
