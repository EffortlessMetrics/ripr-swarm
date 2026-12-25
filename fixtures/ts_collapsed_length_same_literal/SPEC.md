# Fixture: ts_collapsed_length_same_literal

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
  --root fixtures/ts_collapsed_length_same_literal/input \
  --diff fixtures/ts_collapsed_length_same_literal/diff.patch \
  --mode fast
```

## Then

The edit changes `return "user";` to `return "mate";`. Both literals have length 4, so `.length` reads the same value before and after and the assertion cannot tell them apart: the finding does not read `exposed`. It reads `weakly_exposed` and says why: the read gives the same value for the old and the changed code, whether or not the line runs, so what is missing is a check of the text itself.

## Must Not

- Read `exposed` because the asserted expression names the owner call.
- Lower `ts_collapsed_length_changed_literal`, where the two literals differ in
  length; that fixture is the control.
- Lower an assertion on the whole value (`expect(role("bo")).toBe("user")`) or on
  a projection this rule does not compute (`.toUpperCase()`).

The expected class is pinned per finding (`expected/check.json`, checked by
`check-fixture-contracts`):

```expected-classes
probe:src_m.ts:typescript_preview:4f44b0e6 -> weakly_exposed
```

Separate executed evidence, not a ripr claim (vitest 5.1.2, node 22, run on the
same trees outside this repository): the test passes before the edit (exit 0) and after it (exit 0).
