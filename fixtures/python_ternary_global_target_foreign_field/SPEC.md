# Fixture: python_ternary_global_target_foreign_field

Spec: RIPR-SPEC-0238
Spec: RIPR-SPEC-0108

## Given

`refresh(ok)` declares `global code` and sets `code = 200 if ok else 500`. A test calls `refresh(False)`, then builds an unrelated `Response(500)` and asserts `response.code == 500`. It never reads `app.status.code`.

## When

The false arm changes from `500` to `503`. The test still passes on the edit.

## Then

One `weakly_exposed` finding. The declared global is read only as `status.code`, so the test's `response.code`, another object's field, does not observe it.

## Must Not

Credit `changed_sink_token` because the bare name `code` appears in `response.code` (CodeRabbit review on #19183). That would promote the finding to `exposed`.
