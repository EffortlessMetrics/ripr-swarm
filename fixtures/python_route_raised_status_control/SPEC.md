# Fixture: python_route_raised_status_control

Spec: RIPR-SPEC-0238

## Given

A route handler raises the framework's `HTTPException` for a missing item.
The test requests a missing item and compares `response.status_code` with
404. Another handler of the application also raises 404, at a path the
request cannot match. The edit changes the status from 404 to 409.

## When

`cargo xtask fixtures python_route_raised_status_control`

## Then

The finding reads `exposed`: only the changed raise could have answered 404,
so the test reaches it (#20407).

The expected static class per finding (machine-checked against
`expected/check.json` by `check-fixture-contracts`, #12928):

```expected-classes
probe:src_main.py:python_preview:v1-ddb282e2 -> exposed
```

## Must Not

- Report `missing_import_graph` because the changed line names an imported class.
