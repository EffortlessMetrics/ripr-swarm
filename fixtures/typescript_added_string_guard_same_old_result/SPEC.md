# Fixture: typescript_added_string_guard_same_old_result

Spec: RIPR-SPEC-0243
Spec: RIPR-SPEC-0108

## Given

The guard of `typescript_string_prefix_guard_entered`, tested with an empty protocol.

## When

The change adds the guard (#12459). Run:

```bash
cargo xtask fixtures typescript_added_string_guard_same_old_result
```

## Then

The old function returns `"" + input`, the asserted value, so the test passes on
both versions. The guard reads `weakly_exposed`.

## Must Not

- Read the guard as `exposed` because the test enters it.
- Claim a runtime result from this static fixture.
