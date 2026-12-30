# Fixture: typescript_destructured_class_shadow

Spec: RIPR-SPEC-0243

Additional contract: #20127.

## Given

`items(2)` returns `[6]` where it returned `[4]`. The only test destructures its
own `Cart` over the import of the same name and asserts on an instance of
that class. The imported method never runs.

## When

Analyze the committed change in `diff.patch` with the TypeScript adapter.

## Then

The finding is `no_static_path` with no related test. The honesty corpus
independently rejects promotion to `exposed`, even if the golden report is
regenerated.

The expected class per finding (read independently of the golden,
`check-fixture-contracts`):

```expected-classes
probe:src_cart.ts:typescript_preview:42519e6d -> no_static_path
```

## Must Not

- Credit the imported class because the name matches.
- Infer a runtime mutation result from static evidence.
