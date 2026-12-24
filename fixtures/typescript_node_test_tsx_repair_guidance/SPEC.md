# Fixture: typescript_node_test_tsx_repair_guidance

Spec: RIPR-SPEC-0085

Issue: #17346

## Given

A `node:test` project (`scripts.test` is `node --test test/`) whose related test
is `test/clamp.test.tsx`, asserting with `node:assert`. The changed predicate
`x > 10` -> `x >= 10` in `src/clamp.tsx` is not discriminated: no test calls
`clamp(10)`.

## When

`ripr check` analyzes the diff against the TypeScript preview adapter.

## Then

Node runs `.ts` test files by stripping types but has no loader for `.tsx` or
JSX: in this ES module package `node --test test/clamp.test.tsx` fails with
`ERR_UNKNOWN_FILE_EXTENSION`. (A CommonJS `.jsx` holding plain JavaScript does
run; ripr does not read the package mode or syntax here, so it withholds the
command for every `.tsx`/`.jsx` file rather than print one that may fail.)
No verify command is printed, the repair packet is not ready, the finding
carries `typescript_package_limitation: node_test_extension_unloadable`, and the
card's reason names the file and the missing loader.

The expected static class per finding (machine-checked against
`expected/check.json` by `check-fixture-contracts`, #12928):

```expected-classes
probe:src_clamp.tsx:typescript_preview:e0b22225 -> weakly_exposed
```

## Must Not

- Print `node --test test/clamp.test.tsx` as a verify command.
- Mark the repair packet ready.
