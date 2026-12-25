# Fixture: python_route_raised_status_from_helper

Spec: RIPR-SPEC-0238

## Given

The handler first calls `check`, which also raises 404, and the test
requests an item that `check` rejects. The edit changes the status of the
handler's own raise, which the test never reaches.

## When

`cargo xtask fixtures python_route_raised_status_from_helper`

## Then

The finding reads `static_unknown`: another line may have answered the 404
that the test compares with (#20407).

The expected static class per finding (machine-checked against
`expected/check.json` by `check-fixture-contracts`, #12928):

```expected-classes
probe:src_main.py:python_preview:v1-ddb282e2 -> static_unknown
```

## Must Not

- Credit the changed raise with a status that a helper of the handler raises.
