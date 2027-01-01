# Fixture: javascript_dropped_term_dead_store_control

Spec: RIPR-SPEC-0248

## Given

A JavaScript owner `wrap(a, b)` adds the term `b` to a local it never reads
again (`const unused = a + b;` becomes `const unused = a + b + b;`). The
returned `a + b` is unchanged. The only related test asserts
`expect(wrap(1, 5)).toBe(6)` exactly. Its `b` is `5`, so the term is
non-zero, but the test passes on both versions because the changed sum never
reaches the returned value (#18872).

The fixture workspace enables the TypeScript preview adapter, which also
reads JavaScript, via `ripr.toml`:

```toml
[languages]
enabled = ["rust", "typescript"]
```

## When

```bash
ripr check \
  --root fixtures/javascript_dropped_term_dead_store_control/input \
  --diff fixtures/javascript_dropped_term_dead_store_control/diff.patch
```

## Then

The adapter reads the change as one added additive term `b`, folds it to
`5` for the tested call, and keeps the finding `weakly_exposed`: the changed
line is not the returned expression, so the non-zero term is not shown to
reach the asserted value.

Expected classes (checked by `check-fixture-contracts`):

```expected-classes
probe:src_wrap.js:typescript_preview:9db1f9ea -> weakly_exposed
```

Re-bless this fixture on Linux when the classifier wording or the digest changes:
`cargo xtask goldens bless javascript_dropped_term_dead_store_control --reason "RIPR-SPEC-0248:
<reviewed change>"`, which records the reason in a new file under this fixture's `expected/bless-log/`.

## Must Not

- Promote the finding to `exposed` because the term is non-zero for the
  tested call and the assertion is exact (#18872).
