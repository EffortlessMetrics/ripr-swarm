# Fixture: ts_multiline_object_changed_field

Spec: RIPR-SPEC-0243

Rule: 24 (#17981: a field of a returned object literal written one field per
line is the same changed field as in the one-line spelling).

## Given

`mk(name)` returns an object literal written one field per line:
`id`, `name`, `role`, `tags`. The only related test asserts `mk("bo").role`, the field the edit changes.

The fixture workspace enables the TypeScript preview adapter via `ripr.toml`.

## When

```bash
ripr check \
  --root fixtures/ts_multiline_object_changed_field/input \
  --diff fixtures/ts_multiline_object_changed_field/diff.patch \
  --mode fast
```

## Then

The edit changes one line, `role: "user"` to `role: "member"`. The assertion reads the changed field off the owner's result with an exact matcher, so the finding keeps `exposed`. This is the control for `ts_multiline_object_sibling_field`: a rule that lowered every read off a multi-line literal would be too broad.

## Must Not

- Read `weakly_exposed` because the literal spans several lines.
- Treat the changed field as an untouched sibling.

The expected class is pinned per finding (`expected/check.json`, checked by
`check-fixture-contracts`):

```expected-classes
probe:src_m.ts:typescript_preview:d3ccffaf -> exposed
```

Separate executed evidence, not a ripr claim (vitest 5.1.2, node 22, run on the
same trees outside this repository): the test passes before the edit (exit 0) and fails after it (exit 1).
