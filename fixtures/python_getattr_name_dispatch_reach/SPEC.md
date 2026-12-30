# Fixture: python_getattr_name_dispatch_reach

Spec: RIPR-SPEC-0201

## Given

`Parser.parse` looks a method up with `getattr(self, "_token_led_%s" % kind)`
and calls it. `Parser.handles` looks a `_check_*` method up and only tests that
it exists. A pytest test calls each of the two on a `Parser()`.

## When

```bash
cargo xtask fixtures python_getattr_name_dispatch_reach
```

## Then

- the change in `_token_led_dot` reads `static_unknown` (#21313), related to
  `test_parse_dot` as `helper_owner_call` through `Parser.parse`;
- the change in `_check_dot` stays `no_static_path`: its lookup never calls it.

## Must Not

- Read either finding `exposed`, or give the dispatched relation an oracle.
- Relate `test_handles_dot` to `_check_dot`.
