# Fixture: typescript_changed_constant_boundary

Spec: RIPR-SPEC-0027

## Given

The predicate `x > 5` changes to `x > 4` (#18978). Only the constant
changes, so the old and new code answer differently at `x == 5` alone.

The test asserts `big(4)` and `big(9)` exactly. Both versions return
`false` for 4 and `true` for 9, so the test passes before and after the
edit.

## When

```bash
cargo xtask fixtures typescript_changed_constant_boundary
```

or:

```bash
ripr check \
  --root fixtures/typescript_changed_constant_boundary/input \
  --diff fixtures/typescript_changed_constant_boundary/diff.patch \
  --mode fast --format json
```

## Then

The boundary is read from both lines: the discriminating input is `x == 5`,
the old constant. The test at the new constant `4` does not witness it, so
the finding is `weakly_exposed`, and the missing check names `x == 5`.

## Must Not

- Classify the changed predicate as `exposed` because a test calls `big(4)`.
- Name the new constant (`x == 4`) as the missing check: both versions
  agree there.
