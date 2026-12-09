# Fixture: ts_multiline_object_sibling_field

Spec: RIPR-SPEC-0243

Rule: 24 (#17981: a field of a returned object literal written one field per
line is the same changed field as in the one-line spelling).

## Given

`mk(name)` returns an object literal written one field per line:
`id`, `name`, `role`, `tags`. The only related test asserts `mk("bo").name`, a field the edit never touches.

The fixture workspace enables the TypeScript preview adapter via `ripr.toml`.

## When

```bash
ripr check \
  --root fixtures/ts_multiline_object_sibling_field/input \
  --diff fixtures/ts_multiline_object_sibling_field/diff.patch \
  --mode fast
```

## Then

The edit changes one line, `role: "user"` to `role: "member"`. The changed line is one whole field of the owner's returned literal, so the changed field is `role`, and a read of the untouched `name` cannot witness it: the finding reads `weakly_exposed`, never `exposed`. Before #17981 the sibling rule only ran when the whole `return { .. }` sat on the changed line.

## Must Not

- Read `exposed` because the assertion's expression names the owner (`mk("bo")`).
- Lower a test that reads the changed field (`mk("bo").role`), the whole result or
  the changed field through a local alias; `ts_multiline_object_changed_field` is
  that control.
- Widen to a literal that is not plainly the owner's result (a nested function's
  `return`, a literal bound to a local first) or to a changed value that holds a
  call or a write; those keep their old reading.

The expected class is pinned per finding (`expected/check.json`, checked by
`check-fixture-contracts`):

```expected-classes
probe:src_m.ts:typescript_preview:d3ccffaf -> weakly_exposed
```

Separate executed evidence, not a ripr claim (vitest 5.1.2, node 22, run on the
same trees outside this repository): the test passes before the edit (exit 0) and after it (exit 0).
