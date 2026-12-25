# Fixture: python_route_module_client_control

Spec: RIPR-SPEC-0238

## Given

The test module builds `client = TestClient(app)` once at its top level,
over the application that `ping` is registered on. The edit changes the
value of `"status"` in the dict that `ping` returns, and the test compares
that key of the response with the new value.

## When

`cargo xtask fixtures python_route_module_client_control`

## Then

The finding reads `exposed`, as it does when a fixture returns the same
client (#20397).

The expected static class per finding (machine-checked against
`expected/check.json` by `check-fixture-contracts`, #12928):

```expected-classes
probe:src_main.py:python_preview:96c6fec3 -> exposed
```

## Must Not

- Report that the client is not tied to the application because the module builds it.
