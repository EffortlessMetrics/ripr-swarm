# Fixture: python_class_flag_early_return_exposed

Spec: RIPR-SPEC-0238

Additional contract: #18853; RIPR-SPEC-0108 (honesty corpus).

## Given

The same test and edit as `python_class_flag_early_return_weak`, but the
class binds `enabled = True`, so the early return is not taken and the
assertion runs. The real test fails on the edit.

## When

Analyze the committed change in `diff.patch`.

## Then

The finding stays `exposed`: an early return the class body settles as not
taken leaves the assertion after it read.

```expected-classes
probe:pkg_sizes.py:python_preview:v1-f48f2b04 -> exposed
```

## Must Not

- Withhold credit from an assertion after an early return that is not taken.
- Infer a runtime mutation result from static evidence.
