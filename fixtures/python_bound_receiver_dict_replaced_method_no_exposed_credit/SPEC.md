# Fixture: python_bound_receiver_dict_replaced_method_no_exposed_credit

Spec: RIPR-SPEC-0238

Additional contract: #19495 item 3; RIPR-SPEC-0108 (honesty corpus).

## Given

`Counter.bump` returns `by + 2`. The edit changes the added amount. The test
replaces the method through the instance dict
(`counter.__dict__["bump"] = lambda by: 5`) and asserts
`counter.bump(3) == 5`, so the owner never runs. A second test writes the
same stand-in through a call, `counter.__dict__.update(bump=lambda by: 5)`.
Both tests pass before and after the edit.

## When

Analyze the committed change in `diff.patch`.

## Then

The finding stays `weakly_exposed`: a write to the receiver's `__dict__` (or
`vars(receiver)`) under the method's name, by subscript or through
`.update(...)` / `.setdefault(...)`, withholds the bound-receiver credit, like
an assignment to `<receiver>.bump`.

The finding carries no Python repair card: the only related test replaces the
method on its receiver, so it is not a runnable repair target for
`Counter.bump` (RIPR-SPEC-0238, #11058). The fixture has no `repair_cards.toml`.

```expected-classes
probe:app_counter.py:python_preview:b1a2e2d0 -> weakly_exposed
```

## Must Not

- Credit an assertion on a method the test replaced through the instance dict.
- Infer a runtime mutation result from static evidence.
