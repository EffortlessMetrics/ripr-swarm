# Fixture: typescript_module_entry_beyond_call_bound

Spec: RIPR-SPEC-0243

Additional contract: #17562.

## Given

`src/index.js` exports `rank`, which reaches the private `prepare` through four plain same-module calls (`rank` → `outer` → `middle` → `inner` → `prepare`). The edit changes `prepare`'s `toLowerCase()` to `toUpperCase()`. The Jest test calls `rank('A', 'a')` and expects `true`.

## When

Analyze the committed change in `diff.patch` with the TypeScript adapter.

## Then

The test reaches `prepare` through a call chain longer than the three-call bound, so the finding is `static_unknown`, and its limitation says the related tests reach `prepare` only through same-module callers more than 3 calls away (`rank`).

## Must Not

- Report `no_static_path` or "0 related tests" for an owner that an exported function reaches through a plain call chain of four to eight calls.
- Report `exposed` from reach this deep.
- Infer a runtime mutation result from static evidence.
