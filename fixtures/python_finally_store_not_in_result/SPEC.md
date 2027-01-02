# Fixture: python_finally_store_not_in_result

Spec: RIPR-SPEC-0238
Spec: RIPR-SPEC-0108

## Given

`charge` stores an amount into the module dict `LAST` in a `finally:` block and returns `amount + 1`. Nothing else names the dict. A test asserts `charge(1) == 2`.

## When

The stored value changes to `-amount`. The result is the same, so the test passes on both versions.

## Then

One `weakly_exposed` finding whose missing check asks for an assertion that reads `LAST["amount"]` after the call (#23208).

The expected static class per finding (machine-checked against
`expected/check.json` by `check-fixture-contracts`, #12928):

```expected-classes
probe:app_svc.py:python_preview:70fc3b93 -> weakly_exposed
```

## Must Not

Credit the assertion on the result because it names the owner.
