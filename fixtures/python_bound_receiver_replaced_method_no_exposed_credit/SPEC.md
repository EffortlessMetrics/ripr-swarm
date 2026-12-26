# Fixture: python_bound_receiver_replaced_method_no_exposed_credit

Spec: RIPR-SPEC-0238

Additional contract: #19409; RIPR-SPEC-0108 (honesty corpus).

## Given

`Counter.bump` returns `by + 2`. The edit changes the added amount. The test
replaces the method on the instance (`counter.bump = lambda by: 5`) and
asserts `counter.bump(3) == 5`, so the owner never runs. The real test passes
before and after the edit.

## When

Analyze the committed change in `diff.patch`.

## Then

The finding stays `weakly_exposed`: an assignment to `<receiver>.bump` in the
test withholds the bound-receiver credit.

```expected-classes
probe:app_counter.py:python_preview:b1a2e2d0 -> weakly_exposed
```

## Must Not

- Credit an assertion on a method the test replaced before the call.
- Infer a runtime mutation result from static evidence.
