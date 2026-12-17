# Fixture: typescript_only_elsewhere_in_file

Spec: RIPR-SPEC-0243

Additional contract: RIPR-SPEC-0108; #17986.

## Given

An exported `price(q)` returns `q * 3`; the change makes it return
`q * 4`. The test file holds two Vitest tests: one asserts
`expect(price(2)).toBe(6)` and the other asserts nothing about `price`.
The other test is registered with `it.only`.

## When

Analyze the committed change in `diff.patch` with the TypeScript adapter.

## Then

The finding is `static_unknown` and names `typescript_conditional_registration`:
the runner skips the pinning test because another registration of the file
is focused (RIPR-SPEC-0243 rule 20, amended for #17986), so its assertion
earns no credit.

The honesty corpus independently rejects promotion to `exposed`, even if
the golden report is regenerated.

Separate executed evidence, recorded when the fixture was added (vitest
3.2.4, node 22): the suite exits 0 before the change and exits 0 after it
(1 passed, 1 skipped).

```expected-classes
probe:src_m.ts:typescript_preview:18702c69 -> static_unknown
```

## Must Not

- Credit a test the runner skips because a sibling registration is focused.
- Infer a runtime mutation result from static evidence.
