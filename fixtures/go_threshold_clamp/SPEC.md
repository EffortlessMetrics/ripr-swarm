# Fixture: go_threshold_clamp

Spec: RIPR-SPEC-0414

## Given

The integer clamp returns max above the threshold and x below it. At equality x already equals max. Flipping strictness changes no integer result. A demand for an equality discriminator must fail.

Setting the equality row’s `distinguishes` field to `true` must fail
even though the test reaches the changed predicate.

## When

Run `cargo xtask fixtures go_threshold_clamp` for the CLI and
`cargo test -p ripr --test go_owner_contract threshold_clamp` for the source answer key.

## Then

The default CLI reports one unsupported changed Go file, incomplete analysis and zero findings.
The source answer key records the obligations for a future semantic producer.

## Must Not

Credit a zero-finding CLI result as a semantic match or run the Go tests.
