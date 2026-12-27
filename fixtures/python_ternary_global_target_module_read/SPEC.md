# Fixture: python_ternary_global_target_module_read

Spec: RIPR-SPEC-0238
Spec: RIPR-SPEC-0108

## Given

`refresh(ok)` declares `global code` and sets `code = 200 if ok else 500`. A test calls `refresh(False)` and asserts `app.status.code == 500`, reading the module attribute the owner writes.

## When

The false arm changes from `500` to `503`. The test fails on the edit.

## Then

One `exposed` finding through `changed_sink_token`: the assigned name is module state declared `global`, so the test's read of `app.status.code` observes it.

## Must Not

Treat `code` as a function local and drop it from the changed-sink tokens, which would lower the finding to `weakly_exposed` (review finding on #17701; the genuinely local case is `python_ternary_local_target_foreign_field`).
