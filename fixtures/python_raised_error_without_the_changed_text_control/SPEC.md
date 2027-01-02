# Fixture: python_raised_error_without_the_changed_text_control

Spec: RIPR-SPEC-0238

## Given

`check_host` strips the brackets of an address before it looks the host up, and
`look_up` raises with the host in the message. The test looks up `"[1:2:x]"` and reads the host in the message.

## When

`host.strip("[]")` becomes `host.strip("[]x")`.

## Then

One `exposed` finding: the new line also strips the `x`, and the test fails.

The expected static class per finding (machine-checked against
`expected/check.json` by `check-fixture-contracts`, #12928):

```expected-classes
probe:src_lib.py:python_preview:672f8e2f -> exposed
```

## Must Not

Lower a change that the test notices.
