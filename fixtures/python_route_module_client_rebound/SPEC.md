# Fixture: python_route_module_client_rebound

Spec: RIPR-SPEC-0238

## Given

The test module builds `client = TestClient(app)` over the application of
`src/main.py`, then binds `client` again to a client over `src/stub.py`,
which serves the same path and returns the new value. The edit changes the
dict that `ping` in `src/main.py` returns, and the test passes on the old
and the new code.

## When

`cargo xtask fixtures python_route_module_client_rebound`

## Then

The finding reads `static_unknown`: the name has two bindings, so the
application that answers is not known (#20397).

The expected static class per finding (machine-checked against
`expected/check.json` by `check-fixture-contracts`, #12928):

```expected-classes
probe:src_main.py:python_preview:96c6fec3 -> static_unknown
```

## Must Not

- Tie a client to an application by one of two module-level bindings.
