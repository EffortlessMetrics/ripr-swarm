# Fixture: python_raised_error_without_the_changed_text

Spec: RIPR-SPEC-0238
Spec: RIPR-SPEC-0108

## Given

`check_host` strips the brackets of an address before it looks the host up, and
`look_up` raises with the host in the message. The test looks up `"bar"`, which holds no bracket.

## When

`host.strip("[]")` becomes `host.strip("[]x")`.

## Then

One `weakly_exposed` finding: both versions raise the same error (#23330).

The expected static class per finding (machine-checked against
`expected/check.json` by `check-fixture-contracts`, #12928):

```expected-classes
probe:src_lib.py:python_preview:672f8e2f -> weakly_exposed
```

## Must Not

Credit the check of an error that does not show the changed value.
