# Fixture: python_built_object_member_reads_argument

Spec: RIPR-SPEC-0238
Spec: RIPR-SPEC-0108

## Given

The same factory, and a test that also checks `user.role` (#20390).

## When

The factory passes `role="user"` instead of the caller's role, and the check of `user.role` fails.

## Then

One `exposed` finding: a strong assertion reads the attribute that holds the changed argument.

## Must Not

Withhold the credit because another assertion reads only the name. This control bounds the #20390 demotion.
