# Fixture: typescript_mock_only_observer_not_credited

Spec: RIPR-SPEC-0108
Related spec: RIPR-SPEC-0027
Issue: #17532

## Given

`price` returns `fee(amount - 10)` for amounts above 100 and the edit makes it `fee(amount - 20)`. The only
test file replaces `../src/fee` with `vi.mock("../src/fee", () => ({ fee: () => 5 }))` and asserts
`price(150)` is `5`.

Run for real with Vitest 3, the test suite passes on the old tree and on the new tree,
so the tests do not tell the two apart.

## When

```bash
cargo xtask fixtures typescript_mock_only_observer_not_credited
```

## Then

The `return_value` finding is not `exposed` (it reads `static_unknown` today) and carries the
`mocked_module` static limit: the only observer sees the mock's constant.

`typescript_unrelated_mock_in_other_test_file_exposed_without_limit` is the other half of the pair.

## Must Not

- Credit an exact assertion that only observes a mocked dependency's constant.
- Claim from static evidence that the test catches the change.
