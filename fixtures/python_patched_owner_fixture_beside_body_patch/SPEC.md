# Fixture: python_patched_owner_fixture_beside_body_patch

Spec: RIPR-SPEC-0238

## Given

An autouse fixture replaces `price` with a stand-in that returns `x * 2`.
The test patches `os.getcwd`, which `price` cannot reach, and compares
`price(3)` with 6. The edit changes `price` to `x * 3`, and the test still
passes.

## When

`cargo xtask fixtures python_patched_owner_fixture_beside_body_patch`

## Then

The finding reads `static_unknown` with `mocked_module`: the test reads the
stand-in, and a harmless patch in its body does not change that.

## Must Not

- Credit a test whose fixture replaces the changed function, whatever the test's own body patches.
