# Fixture: collection_argument_plain_discarded

Spec: RIPR-SPEC-0094

## Given

The test passes its vector to `add`, then empties the same vector with
`truncate(0)` and pushes the expected value itself.

## When

The push payload changes from `x` to `x * 1`.

## Then

The assertion reads only the test's own push. Both the call-deletion and
side-effect findings stay `weakly_exposed`. The test passes with the push
deleted or with a wrong value pushed.

## Must Not

- Credit an assertion on a vector the test emptied and refilled as observing
  the original push.
