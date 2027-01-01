# Fixture: typescript_module_entry_unreached_export

Spec: RIPR-SPEC-0243

Additional contract: #17562.

## Given

The same module as `typescript_module_entry_beyond_call_bound`, with the same `prepare` change, but the Jest test only calls the export `other`, which never calls `prepare`.

## When

Analyze the committed change in `diff.patch` with the TypeScript adapter.

## Then

No test reaches `prepare`, so the finding stays `no_static_path`. The longer call-chain bound only adds entries for exports whose calls do reach the owner.

## Must Not

- Relate a test to `prepare` because another export of the module reaches it.
- Infer a runtime mutation result from static evidence.
