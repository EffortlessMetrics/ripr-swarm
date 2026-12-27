# Fixture: typescript_added_string_guard_pinned

Spec: RIPR-SPEC-0243
Spec: RIPR-SPEC-0108

## Given

`withProtocol` gains `if (input.startsWith("data:")) return input;`. Its test
asserts the exact result of `withProtocol("data:text/plain,hi", "https://")`.

## When

The change adds the guard (#12459). Run:

```bash
cargo xtask fixtures typescript_added_string_guard_pinned
```

## Then

The old function returns a string that begins with `https://`, so the assertion
fails without the guard. The guard reads `exposed`.

## Must Not

- Ask for a test of the guard that is already there.
- Claim a runtime result from this static fixture.
