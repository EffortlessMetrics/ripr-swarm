# Fixture: python_forwarded_param_dropped

Spec: RIPR-SPEC-0028

## Given

A thin wrapper `load` forwards its defaulted `parse_float` parameter to `loads`. The only
related test calls `load(fp)` and never passes `parse_float`.

## When

The edit drops `parse_float=parse_float` from the forwarding call. The fixture input is the
after-edit tree.

## Then

The changed owner has one `weakly_exposed` finding: the test passes before and after the
edit, so no static evidence shows it observes the dropped forwarding (#17976).

## Must Not

Promote the changed owner to `exposed` or report a clean result. RIPR-SPEC-0108
independently enforces the count, class and `must_not_promote`.

The weak finding carries one `direct` repair card: the related test calls the changed
owner, so the missing discriminator is a direct `parse_float` argument plus an assertion
on its effect.
