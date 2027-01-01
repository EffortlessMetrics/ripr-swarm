# Fixture: python_class_flag_early_return_weak

Spec: RIPR-SPEC-0238

Additional contract: #18853; RIPR-SPEC-0108 (honesty corpus).

## Given

A unittest class binds `enabled = False` in its body, and its test returns
early with `if not self.enabled: return` before
`self.assertEqual(size(1), "1 Byte")`. The edit changes the `"1 Byte"`
return of `size`. The real test passes before and after the edit, because
the assertion never runs.

## When

Analyze the committed change in `diff.patch`.

## Then

The finding is `weakly_exposed`: the early return is taken, so the
assertion after it is not read and supplies no oracle.

```expected-classes
probe:pkg_sizes.py:python_preview:v1-f48f2b04 -> weakly_exposed
```

## Must Not

- Credit an assertion after an early return whose condition the class body
  settles as taken.
- Infer a runtime mutation result from static evidence.
