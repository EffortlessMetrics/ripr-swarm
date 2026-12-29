# Fixture: typescript_changed_constant_wrong_expected

Spec: RIPR-SPEC-0027

## Given

The comparison changes from `x === 10` to `x === 11` (#22431). Both tests
call `f(11)`. This call returned `'n'` before the edit and returns `'y'` now.
The first test expects `'zz'`. The second uses `.resolves` on a string.
Both tests fail on both versions.

## When

```bash
ripr check \
  --root fixtures/typescript_changed_constant_wrong_expected/input \
  --diff fixtures/typescript_changed_constant_wrong_expected/diff.patch \
  --mode fast
```

## Then

The predicate reads `weakly_exposed`. Both tests reach the boundary with
strong exact-value assertions. Neither assertion distinguishes the edit.
The finding has no confirmed headline oracle. The repair remains advisory.

## Must Not

- Credit either test just because it calls `f(11)`.
- Report that the tests miss the boundary input.

```expected-classes
probe:src_m.ts:typescript_preview:19e80e9c -> weakly_exposed
```
