# Fixture: python_parametrize_case_runs_boundary_call_control

Spec: RIPR-SPEC-0238

Additional contract: #21693; RIPR-SPEC-0108 (honesty corpus).

## Given

The same change and test as `python_parametrize_case_skips_boundary_call`, except that
the case on the boundary is `(True, 100, 5)`, so it makes the call. The real
test fails after the edit.

## When

Analyze the committed change in `diff.patch`.

## Then

The finding stays `exposed`: a call under a condition is an input for every
case that meets the condition.

```expected-classes
probe:src_shipping.py:python_preview:7c358172 -> exposed
```

## Must Not

- Withdraw credit from a call only because it stands under a condition.
- Infer a runtime mutation result from static evidence.
