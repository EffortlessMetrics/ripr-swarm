# Fixture: go_threshold_discount

Spec: RIPR-SPEC-0414

## Given

At totals 99 and 101 both predicates return the same discount. At 100 the candidate returns 10 and the predecessor returns 0. Removing only the equality row leaves two matching tests with no discriminator.

With the equality test removed, both surviving inputs agree across the two
predicates. Flipping only the equality row’s `distinguishes` field to
`false` must fail the source contract.

## When

Run `cargo xtask fixtures go_threshold_discount` for the CLI and
`cargo test -p ripr --test go_owner_contract threshold_discount` for the source answer key.

## Then

The default CLI reports one unsupported changed Go file, incomplete analysis and zero findings.
The source answer key records the obligations for a future semantic producer.

## Must Not

Credit a zero-finding CLI result as a semantic match or run the Go tests.
