# Fixture: typescript_measure_named_field

Spec: RIPR-SPEC-0243

Corpus case: `ts_measure_named_field_is_not_the_instance` (issue #21511).

## Given

`Box.add` (src/box.ts) gains a guard that calls `this.flush()` and returns once
five items are held. `flush` writes `items`. The only test adds one item and
asserts `expect(box.size).toBe(1)`, where `size` is a plain field `Box`
declares.

The fixture workspace enables the TypeScript preview adapter via `ripr.toml`.

## When

```bash
ripr check \
  --root fixtures/typescript_measure_named_field/input \
  --diff fixtures/typescript_measure_named_field/diff.patch \
  --mode fast
```

## Then

The `this.flush();` finding reads `weakly_exposed`: the call cannot write
`size`, so the assertion on it does not observe the call.

## Must Not

- Read a declared field named `size` or `length` as a measure of the whole
  instance, which any callee could change.
- Run any TypeScript runtime; static preview evidence only.

The expected classes are pinned per finding (`expected/check.json`, checked by
`check-fixture-contracts`):

```expected-classes
probe:src_box.ts:typescript_preview:20c431e7 -> weakly_exposed
probe:src_box.ts:typescript_preview:93e66e38 -> weakly_exposed
probe:src_box.ts:typescript_preview:421b4ec5 -> weakly_exposed
```

Re-bless this fixture on Linux when the classifier wording or the digest changes:
`cargo xtask goldens bless typescript_measure_named_field --reason "RIPR-SPEC-0243:
<reviewed change>"`, which records the reason in a new file under this fixture's `expected/bless-log/`.
