# Fixture: typescript_node_assert_throws_template_message

Spec: RIPR-SPEC-0243

Additional contract: #17576.

## Given

`setPriority` throws `` new ReferenceError(`No item with the id "${id}" exists.`) ``; the change appends the word `here` to the template message. A `node:test` test asserts `assert.throws(() => setPriority(['a'], 'b'), { name: 'ReferenceError', message: 'No item with the id "b" exists.' })`, which fails on the changed message (checked with `node --test` on node 22).

## When

Analyze the committed change in `diff.patch` with the TypeScript adapter.

## Then

The finding is `exposed` with an `exact_error_variant` oracle: both sides fill the same interpolation from the same expression, the pinned message can be the whole old message, and no fill of the new pieces can produce it.

## Must Not

- Read a full message against a template with the same holes as broad error evidence.
- Infer a runtime mutation result from static evidence.
