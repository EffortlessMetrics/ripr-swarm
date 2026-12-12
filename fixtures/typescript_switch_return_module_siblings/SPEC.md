# Fixture: typescript_switch_return_module_siblings

Spec: RIPR-SPEC-0243

## Given

`src/price.ts` holds the switch-return owner `price` from
`typescript_switch_return_weak_oracle`, but inside an ordinary module
(issue #18074): a type-only import, a comment above the owner, and an
exported sibling function `describe` after it. The `silver` arm changes
`return 5;` to `return 7;`. The only related test calls `price('silver')`
and checks the result with `expect(result).toBeLessThan(100)`, a weak
relational oracle that both `5` and `7` pass.

## When

```bash
ripr check \
  --root fixtures/typescript_switch_return_module_siblings/input \
  --diff fixtures/typescript_switch_return_module_siblings/diff.patch \
  --mode fast --json
```

## Then

- the selected `silver` arm reads `weakly_exposed` with the missing
  discriminator `return value == 7`, the same reading as the
  single-function fixture: the import, the comment and the sibling
  declaration cannot rebind `price`.

## Must Not

- Turn the weak relational oracle into `exposed`, or claim a runtime
  mutation outcome from static evidence.
- Drop to `infection_unknown` only because the module holds more than the
  owner.
