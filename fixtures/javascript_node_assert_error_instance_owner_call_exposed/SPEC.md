# Fixture: javascript_node_assert_error_instance_owner_call_exposed

Spec: RIPR-SPEC-0243
Spec: RIPR-SPEC-0108

Rule: positive control for the #18876 instance-form error payload
owner-call guard.

## Given

`parse(header)` throws `new TypeError('invalid media type')` for a header
without `/`; `parseStrict(header)` throws the same message for an empty
header. The only related `node:test` test checks
`assert.strictEqual(parse('Text/HTML'), 'text/html')` and
`assert.throws(() => parse('text'), new TypeError('invalid media type'))`.

The fixture workspace enables the TypeScript preview adapter (which reads
JavaScript) via `ripr.toml`.

## When

`parse`'s message changes to `'invalid media-type'`. Run:

```bash
cargo xtask fixtures javascript_node_assert_error_instance_owner_call_exposed
```

## Then

The payload assertion wraps a call of `parse` that reaches the changed line,
so the pinned old message separates the versions and the finding keeps
`exposed` static evidence. `node --test` fails on the edit.

## Must Not

- Demote a built-in error instance payload whose thrown callback calls the
  owner.
- Claim a runtime result from this static fixture.

The expected class is pinned per finding (`expected/check.json`, checked by
`check-fixture-contracts`):

```expected-classes
probe:index.js:typescript_preview:53cdf43e -> exposed
```
