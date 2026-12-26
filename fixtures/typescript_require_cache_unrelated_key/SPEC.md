# Fixture: typescript_require_cache_unrelated_key

Spec: RIPR-SPEC-0243

Additional contract: RIPR-SPEC-0108; #21706.

## Given

A CommonJS module exports `status(err)`, and the change alters its fallback
value (`400` to `422`). The one test writes the module cache twice, under
the literal key `'unrelated-fake-key'` and under a `const` bound once to
`'fake-plugin'`, then asserts `status({})` exactly.

## When

Analyze the committed change in `diff.patch` with the TypeScript adapter.

## Then

The finding is `exposed`: the module table is keyed by absolute file names,
and neither key is one or names the `v` module, so the asserted call runs the
changed `status`.

```expected-classes
probe:lib_v.js:typescript_preview:e8aea0fd -> exposed
```

Separate executed evidence, recorded when the fixture was added
(`node --test`, node 22): this test exits 0 on the old line and exits 1 on
the new line.

The honesty corpus independently requires this case to stay `exposed`.

## Must Not

- Withhold the relation for a cache write whose key cannot name the owner's
  module.
- Infer a runtime mutation result from static evidence.
