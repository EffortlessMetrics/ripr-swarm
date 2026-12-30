# Fixture: ts_collapsed_length_changed_literal

Spec: RIPR-SPEC-0243

Rule: 24 (#17980: an asserted projection of the owner call that is the same for
the old and the new returned literal does not witness the change).

## Given

`role(name)` is a function whose only statement is `return "user";`. The only
related test asserts `expect(role("bo").length).toBe(4)`.

The fixture workspace enables the TypeScript preview adapter via `ripr.toml`.

## When

```bash
ripr check \
  --root fixtures/ts_collapsed_length_changed_literal/input \
  --diff fixtures/ts_collapsed_length_changed_literal/diff.patch \
  --mode fast
```

## Then

The edit changes `return "user";` to `return "member";`. The literals have lengths 4 and 6, so `.length` differs between them and the exact assertion on it keeps `exposed`. This is the control for `ts_collapsed_length_same_literal`: a rule that lowered every `.length` read would be too broad.

## Must Not

- Read a class other than `exposed` because the assertion reads `.length`
  rather than the whole value.

The expected class is pinned per finding (`expected/check.json`, checked by
`check-fixture-contracts`):

```expected-classes
probe:src_m.ts:typescript_preview:6fb46561 -> exposed
```

Separate executed evidence, not a ripr claim (vitest 5.1.2, node 22, run on the
same trees outside this repository): the test passes before the edit (exit 0) and fails after it (exit 1).
