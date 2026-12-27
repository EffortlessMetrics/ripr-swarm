# Fixture: typescript_blind_test_with_untested_caller

Spec: RIPR-SPEC-0243

Additional contract: RIPR-SPEC-0108; #21048.

## Given

`f(n)` in `src/m.ts` returns `n * 3` instead of `n * 2`. Its own test asserts
`f(0)`, which is 0 on both versions. `g` in `src/g.ts` returns `f(n) + 1`,
and no test calls `g`.

## When

Analyze the committed change in `diff.patch` with the TypeScript adapter.

## Then

The finding stays `weakly_exposed`: a caller that no test calls observes
nothing. Counterpart of `typescript_blind_test_with_tested_caller`.

Separate executed evidence, recorded when the fixture was added (vitest
5.1.2): `npx vitest run` passes before the change and after it.

```expected-classes
probe:src_m.ts:typescript_preview:ce7fb6f2 -> weakly_exposed
```

## Must Not

- Withhold the gap because a caller no test calls exists.
- Infer a runtime mutation result from static evidence.
