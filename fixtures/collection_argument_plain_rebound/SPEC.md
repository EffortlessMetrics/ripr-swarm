# Fixture: collection_argument_plain_rebound

Spec: RIPR-SPEC-0094

## Given

The test passes its vector to `add`, then binds the same name to a fresh vector.

## When

The push payload changes from `x` to `x * 1`.

## Then

The assertion reads the fresh vector. Both the call-deletion and side-effect
findings stay `weakly_exposed`. The test passes with the push deleted or
with a wrong value pushed.

## Must Not

- Credit an assertion on the replacement vector as observing the original push.
