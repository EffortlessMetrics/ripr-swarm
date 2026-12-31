# Fixture: go_skip_activation

Spec: RIPR-SPEC-0414

## Given

Each source call to `Allowed(0)` targets the same changed boundary. One
child skips unconditionally, one consults the aliased `testing.Short`,
one consults an environment variable, and one remains active. A separate
parent stops before registering its child.

## When

Run `cargo xtask fixtures go_skip_activation` for the default CLI and
`cargo test -p ripr --test go_owner_contract skip_activation` for the answer key.
The source rows assume matching selectors. The separate selector control
requests only `TestModes/active`.

## Then

The key pins the five call sites and their individual blockers, with short
mode off, on and unknown in that order. An unknown environment condition
stays unknown under all three configurations. The parent's stop reaches
only its own child. An unselected sibling has a selector mismatch.
The default CLI reports an incomplete Go change.

## Must Not

Read the ambient environment, execute a test to infer static eligibility,
credit a stopped path, or spread a skip across siblings. Promoting the
conditional child, moving a stop to a different row or treating short
mode as known without an explicit setting must fail the source contract.
