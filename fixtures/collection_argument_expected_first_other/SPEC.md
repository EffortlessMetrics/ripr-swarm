# Fixture: collection_argument_expected_first_other

Spec: RIPR-SPEC-0094

## Given

The push is rewritten from `x` to the neutral `x * 1`. The test pushes into
`v` but asserts `assert_eq!(vec![11], w)` on another vector.

## When

The public check path reads the exact fixture and its literal assertion.

## Then

The collection effect findings stay `weakly_exposed`: the expected-first swap
(#18369) reads `w` as the observed operand, and `w` is not the pushed collection.

## Must Not

- Credit the pushed collection from an assertion on another binding.
