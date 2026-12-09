# Fixture: python_env_local_membership_removed_member

Spec: RIPR-SPEC-0238
Spec: RIPR-SPEC-0108

## Given

`disabled()` reads `value = os.environ.get("PKG_DISABLED", "")` and returns `value.casefold() in {...}`. The tests set the variable through `mock.patch.dict(os.environ, ...)` and `monkeypatch.setenv` with `"1"` and `"true"` only. The shape comes from python-dotenv's truthy-flag reader (real-repo sweep, #17643).

## When

`"y"` is removed from the set. No test sets the variable to `"y"`, so every test passes before and after the edit.

## Then

One `weakly_exposed` finding naming `value.casefold() == "y"`: `value` is a local the owner computes, so no test call input is placed on the removed member.

## Must Not

Report the removal as `exposed`. Before #17643 the membership rule did not engage on a non-parameter subject and the strong `is True` oracle credited it.
