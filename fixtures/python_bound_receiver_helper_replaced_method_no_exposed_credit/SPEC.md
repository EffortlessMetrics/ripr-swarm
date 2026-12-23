# Fixture: python_bound_receiver_helper_replaced_method_no_exposed_credit

Spec: RIPR-SPEC-0238

Additional contract: #19495 item 3 (a replacement done inside a helper); RIPR-SPEC-0108 (honesty corpus).

## Given

`Counter.bump` returns `by + 2`. The edit changes the added amount. The test
hands the receiver to a module helper (`prepare(counter)`), which hands it to
a second helper that replaces the method (`target.bump = lambda by: 5`), and
then asserts `counter.bump(3) == 5`. The owner never runs, so the real test
passes before and after the edit.

## When

Analyze the committed change in `diff.patch`.

## Then

The finding stays `weakly_exposed`: the replacement reader follows the
same-module helpers the test calls, through their own calls, and reads each
like the test body, so the bound-receiver and method-result credits are
withheld.

```expected-classes
probe:app_counter.py:python_preview:b1a2e2d0 -> weakly_exposed
```

## Must Not

- Credit an assertion on a method a called helper replaced.
- Infer a runtime mutation result from static evidence.
