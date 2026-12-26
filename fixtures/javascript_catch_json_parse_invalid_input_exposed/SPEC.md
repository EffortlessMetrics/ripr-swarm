# Fixture: javascript_catch_json_parse_invalid_input_exposed

Spec: RIPR-SPEC-0246
Spec: RIPR-SPEC-0108

## Given

The `javascript_catch_json_parse_valid_input` module with a second test that
passes `'{a:1}'`, which is not JSON, and expects `undefined`.

## When

The value the `catch` arm assigns changes from `undefined` to `null`. Run:

```bash
cargo xtask fixtures javascript_catch_json_parse_invalid_input_exposed
```

## Then

The invalid text makes `JSON.parse` throw, so the catch arm runs and the
exact `strictEqual` tells `undefined` from `null`; the positive control for
#17777 keeps `exposed`.

## Must Not

- Withdraw the credit when a related call passes text that is not JSON.
- Claim a runtime result from this static fixture.
