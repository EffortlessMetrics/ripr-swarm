# Fixture: typescript_unrelated_mock_in_other_test_file_exposed_without_limit

Spec: RIPR-SPEC-0108
Related spec: RIPR-SPEC-0027
Issue: #17532

## Given

`isBulk` changes from `qty > 10` to `qty >= 10`. `tests/gate.test.ts` mocks nothing and asserts
`isBulk(10)` is `true`. `tests/report.test.ts` also calls `isBulk` and declares `vi.mock("node:fs")`, a mock
of a module the changed code does not use.

Run for real with Vitest 3, the test suite fails on the old tree and passes on the new
tree, so the tests do tell the two apart.

## When

```bash
cargo xtask fixtures typescript_unrelated_mock_in_other_test_file_exposed_without_limit
```

## Then

The `predicate` finding reads `exposed` and carries no static limit: a module mock applies to the test file
that declares it, and the unmocked file credits the change by itself.

`typescript_mock_only_observer_not_credited` is the other half of the pair.

## Must Not

- Attach the `mocked_module` limit, or its add-an-unmocked-test advice, because another related test file
  mocks some module.
- Claim from static evidence that the test catches the change.
