# Fixture: typescript_exact_assertion_on_changed_branch_control

Spec: RIPR-SPEC-0243

Additional contract: a change the tested inputs cannot show, #20696.

## Given

`label` returns `'zero'` for `0`. One test asserts `label(5)` exactly, the other
runs `expect(label(0)).toBe('zero')`. The changed line is the text `'zero'`.

## When

Analyze the committed change in `diff.patch` with the TypeScript adapter.

## Then

The second test asserts the changed text exactly, so the finding is `exposed`.

```expected-classes
probe:src_label.ts:typescript_preview:680142a1 -> exposed
```

## Must Not

- Withdraw the credit because the first test reads another branch.
