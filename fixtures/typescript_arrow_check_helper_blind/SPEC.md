# Fixture: typescript_arrow_check_helper_blind

Spec: RIPR-SPEC-0243

Additional contract: RIPR-SPEC-0108; #21474.

## Given

`fee` in `src/m.ts` changes from `quantity * 2` to
`quantity * 3`. The test file holds its check in
`const checkFee = (quantity, want) => { .. }`.
The only test calls it for zero items, held in a local.

## When

Analyze the committed change in `diff.patch` with the TypeScript adapter.

## Then

The finding is `weakly_exposed` and names a call that tells the versions
apart: both give `0` for `fee(0)` (RIPR-SPEC-0243 Rule 19 and a change the
tested inputs cannot show).

The honesty corpus independently rejects promotion to `exposed`, even if the
golden report is re-blessed.

Separate executed evidence, recorded when the fixture was added (vitest
5.1.2): `npx vitest run` passes before the change and after it.

```expected-classes
probe:src_m.ts:typescript_preview:93cdf7c7 -> weakly_exposed
```

## Must Not

- Credit a check helper whose calls all give the same result on both versions.
- Infer a runtime mutation result from static evidence.
