# Fixture: javascript_loose_equal_type_changing_edit

Spec: RIPR-SPEC-0247

Additional contract: RIPR-SPEC-0108; #17991.

## Given

A CommonJS owner `port(env)` returns `parseInt(env.PORT, 10)`. The change
drops the conversion: `return env.PORT;`. The only test uses the legacy
loose assertion `assert.equal(port({ PORT: '8080' }), 8080)`.

## When

Analyze the committed change in `diff.patch` with the TypeScript adapter.

## Then

The return-value finding is `weakly_exposed` and the test's oracle reads
`relational_check` / weak (RIPR-SPEC-0247 rule 2, amended for #17991):
`"8080" == 8080`, the owner declares no return type, and the changed line
differs from the old one in more than number literals or one operator, so
static evidence does not show that the value keeps its type. The finding
says that the loose comparison does not show the value's type.

Separate executed evidence, recorded when the fixture was added
(`node --test`, node 22): this test exits 0 on the old line and exits 0 on
the new line.

The honesty corpus independently rejects promotion to `exposed`, even if
the golden report is regenerated.

## Must Not

- Read a loose `==` literal assertion as an exact value check for a change
  that may alter the value's type.
- Infer a runtime mutation result from static evidence.
