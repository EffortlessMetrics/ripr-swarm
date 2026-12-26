# Fixture: python_forwarded_param_bound

Spec: RIPR-SPEC-0028

## Given

A thin wrapper `load` forwards its defaulted `parse_float` parameter to `loads`. A related test
passes `parse_float=str`, which the dropped forwarding would ignore.

## When

The edit drops `parse_float=parse_float` from the forwarding call. The fixture input is the
after-edit tree.

## Then

The changed owner has one `exposed` finding: a related test binds the dropped
parameter, so it can notice the change (control for #17976).

## Must Not

Downgrade this control or report a clean result. RIPR-SPEC-0108
independently enforces the count, class and `must_not_promote`.
