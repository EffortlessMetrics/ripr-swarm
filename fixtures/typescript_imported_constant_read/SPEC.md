# Fixture: typescript_imported_constant_read

Spec: RIPR-SPEC-0243

## Given

`src/consts.ts` changes `LIMIT` from 100 to 101. `src/quota.ts` imports it and
compares it in `overLimit`. The test calls only `overLimit(101)`, whose result
differs between the two versions, and never names `LIMIT` or `consts.ts`.

## When

```bash
cargo xtask fixtures typescript_imported_constant_read
```

## Then

The test relates to the changed constant through `overLimit`, and the finding
reads `static_unknown` (#12950): ripr knows the test runs code that reads the
constant, and does not follow what that code does with it.

## Must Not

- Read `no_static_path`: a test runs the reader.
- Read `exposed` or `weakly_exposed` through the imported reader.
- Offer a repair start.
