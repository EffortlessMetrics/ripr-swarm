# Fixture: python_built_object_unrelated_member

Spec: RIPR-SPEC-0238
Spec: RIPR-SPEC-0108

## Given

One pytest test builds a user with `role="admin"` and checks `user.label()` and `user.name` (#20390, seen on fastapi-problem).

## When

The factory passes `role="user"` instead of the caller's role. Neither `label` nor `name` reads the role, so the test passes before and after the edit.

## Then

One `weakly_exposed` finding: every assertion reads the built object through a member that cannot read the changed argument.

## Must Not

Take an exact assertion on any method of the object as a read of the whole object. Before #20390 the edit was reported as `exposed`.
