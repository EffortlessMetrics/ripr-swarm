# Fixture: collection_argument_expected_first_tuple

Spec: RIPR-SPEC-0094

## Given

The push is rewritten from `x` to the neutral `x * 1`. The test writes the
expected value first: `assert_eq!(vec![11], b.0)`.

## When

The public check path reads the exact fixture and its literal assertion.

## Then

The collection effect findings read `exposed`, the same as the actual-first
`collection_argument_tuple` (#18369): `assert_eq!` does not order its operands.

## Must Not

- Credit an expected side that names a binding (`collection_argument_expected_first_other`).
