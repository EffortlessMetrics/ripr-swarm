# Fixture: typescript_spread_call_shadow

Spec: RIPR-SPEC-0243

Additional contract: #18991.

## Given

`items(2)` returns `[6]` where it returned `[4]`. The only test declares its
own `items` in the test body, over the import of the same name, and asserts
`[...items(2)]`. The imported function never runs.

## When

Analyze the committed change in `diff.patch` with the TypeScript adapter.

## Then

The finding is `no_static_path` with no related test. The honesty corpus
independently rejects promotion to `exposed`, even if the golden report is
regenerated.

The expected class per finding (read independently of the golden,
`check-fixture-contracts`):

```expected-classes
probe:src_items.ts:typescript_preview:f4579827 -> no_static_path
```

## Must Not

- Read the name after `...` as a property of another object, which hides the
  declaration above it.
- Infer a runtime mutation result from static evidence.
