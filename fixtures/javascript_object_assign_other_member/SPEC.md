# Fixture: javascript_object_assign_other_member

Spec: RIPR-SPEC-0243

Additional contract: RIPR-SPEC-0108; #17990.

## Given

A CommonJS module exports `price(q)`, and the change alters its returned
value (`q * 3` to `q * 4`). The test file requires the module as `calc`
and writes another member onto it
(`Object.assign(calc, { other: () => 6 })`); its one test asserts
`calc.price(2)` exactly.

## When

Analyze the committed change in `diff.patch` with the TypeScript adapter.

## Then

The finding is `exposed`: the write names `other`, so the asserted call
still runs the changed `price`. This is the control for
`javascript_object_assign_replaces_owner`, where the write names `price`
and the finding reads `weakly_exposed`.

Separate executed evidence, recorded when the fixture was added
(`node --test`, node 22): this test exits 0 on the old line and exits 1 on
the new line.

The honesty corpus independently requires this control to stay `exposed`.

## Must Not

- Withhold the relation for an `Object.assign` that writes another member.
- Infer a runtime mutation result from static evidence.
