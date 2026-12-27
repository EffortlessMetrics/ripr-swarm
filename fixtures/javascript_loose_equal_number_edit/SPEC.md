# Fixture: javascript_loose_equal_number_edit

Spec: RIPR-SPEC-0247

Additional contract: RIPR-SPEC-0108; #17991.

## Given

A CommonJS owner `price(q)` returns `q * 3`. The change edits the number
literal: `return q * 4;`. The only test uses the legacy loose assertion
`assert.equal(price(2), 6)`.

## When

Analyze the committed change in `diff.patch` with the TypeScript adapter.

## Then

The return-value finding is `exposed` and the test's oracle reads
`exact_value` / strong (RIPR-SPEC-0247 rule 2): the old and new lines are
the same code apart from a number literal, so the value keeps its type and
the coercion-safe literal `6` pins it. This is the second control for
`javascript_loose_equal_type_changing_edit`: the type-change amendment
does not withhold rule 2's credit from an arithmetic edit.

Separate executed evidence, recorded when the fixture was added
(`node --test`, node 22): this test exits 0 on the old line and exits 1 on
the new line.

The honesty corpus independently requires this control to stay `exposed`.

## Must Not

- Read a loose `==` literal assertion weak for a change that differs only
  in a number literal.
- Infer a runtime mutation result from static evidence.
