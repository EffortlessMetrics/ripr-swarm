# Fixture: ts_cross_module_caller_notices

Spec: RIPR-SPEC-0243

Issue: #21401

## Given

`src/a.ts` exports `decodeThing`, whose replacement string the diff changes
from `"%2F"` to `""`. `src/b.ts` imports `decodeThing` and exports
`normalize`, which calls it. The only test asserts
`expect(normalize("a%252Fb")).toBe("/ab")`. The old code gives `"/a/b"`, so
the test fails on it and passes on the changed code.

## When

`ripr check --root input --diff ../diff.patch --format json --mode fast`
exercises the production CLI.

## Then

The finding is `exposed`: the equality on the caller holds on the changed
version alone.

```expected-classes
probe:src_a.ts:typescript_preview:0785697a -> exposed
```

## Must Not

- Report `static_unknown` because no test calls `decodeThing` itself.
- Start a repair.
