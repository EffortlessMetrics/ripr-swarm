# Fixture: python_bound_receiver_setup_replaced_method_no_exposed_credit

Spec: RIPR-SPEC-0238

Additional contract: #22176 (a replacement done before the test); RIPR-SPEC-0108 (honesty corpus).

## Given

`Counter.bump` returns `by + 2`. The edit changes the added amount. The test
class replaces the method through a local name in `setUpClass`
(`target = Counter`, `target.bump = lambda self, by: 5`), and the test then
asserts `counter.bump(3) == 5`. `Counter.state` is replaced the same way, by a
stand-in that returns the changed text, so its assertion repeats the words of
the changed line. The owners never run, so the real tests pass before and after
the edit.

## When

Analyze the committed change in `diff.patch`.

## Then

Both findings stay `weakly_exposed`: the code of the test's file that runs before
the test is read by the rules that read the test body, so the bound-receiver,
method-result and changed-word credits are withheld.

```expected-classes
probe:app_counter.py:python_preview:b1a2e2d0 -> weakly_exposed
probe:app_counter.py:python_preview:v1-e63b41a4 -> weakly_exposed
```

## Must Not

- Credit an assertion on a method the setup of the test replaced.
- Infer a runtime mutation result from static evidence.
