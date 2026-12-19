# Fixture: python_ternary_global_target_module_named_local

Spec: RIPR-SPEC-0238
Spec: RIPR-SPEC-0108

## Given

`refresh(ok)` declares `global code` and sets `code = 200 if ok else 500`. The test imports `from app import status`, calls `refresh(False)`, then rebinds `status = Response(500)` and asserts `status.code == 500`. That reads the local `Response`, not the module.

## When

The false arm changes from `500` to `503`. The test still passes on the edit.

## Then

One `weakly_exposed` finding. A declared global is credited only through a module spelling the test's import provenance gives, and a rebound alias gives none.

## Must Not

Credit `changed_sink_token` because `status.code` spells the owner module's attribute (CodeRabbit follow-up on #19183). That would promote the finding to `exposed`.
