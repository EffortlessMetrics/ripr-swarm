# Fixture: javascript_object_assign_replaces_owner

Spec: RIPR-SPEC-0243

Additional contract: RIPR-SPEC-0108; #17990.

## Given

A CommonJS module exports `price(q)`, and the change alters its returned
value (`q * 3` to `q * 4`). The test file requires the module as `calc`,
writes a substitute over the export at the top level
(`Object.assign(calc, { price: () => 6 })`), and its one test asserts
`calc.price(2)` exactly.

## When

Analyze the committed change in `diff.patch` with the TypeScript adapter.

## Then

The finding is `weakly_exposed` and names
`typescript_spy_fabricated_observer`: the asserted call runs the substitute
the file wrote, not the changed function, so no owner-call relation is
credited through this file (RIPR-SPEC-0243, replaced owner function).

Separate executed evidence, recorded when the fixture was added
(`node --test`, node 22): this test exits 0 on the old line and exits 0 on
the new line.

The honesty corpus independently rejects promotion to `exposed`, even if
the golden report is regenerated.

## Must Not

- Credit an owner call made through a module object the test file wrote a
  substitute onto with `Object.assign`.
- Infer a runtime mutation result from static evidence.
