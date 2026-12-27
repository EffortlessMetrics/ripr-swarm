# Fixture: python_bound_receiver_setup_replaced_method_no_exposed_credit

Spec: RIPR-SPEC-0238

Additional contract: #22176 (a replacement done before the test); RIPR-SPEC-0108 (honesty corpus).

## Given

`Counter.bump` returns `by + 2`. The edit changes the added amount. The test
class replaces the method through a local name in `setUpClass`
(`target = Counter`, `target.bump = lambda self, by: 5`), and the test then
asserts `counter.bump(3) == 5`. The owner never runs, so the real test passes
before and after the edit.

## When

Analyze the committed change in `diff.patch`.

## Then

The finding stays `weakly_exposed`: the code of the test's file that runs before
the test is read by the rules that read the test body, so the bound-receiver
and method-result credits are withheld.

```expected-classes
probe:app_counter.py:python_preview:b1a2e2d0 -> weakly_exposed
```

## Must Not

- Credit an assertion on a method the setup of the test replaced.
- Infer a runtime mutation result from static evidence.
