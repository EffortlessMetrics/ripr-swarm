# Fixture: typescript_switch_return_module_load_statement

Spec: RIPR-SPEC-0243

## Given

`src/price.ts` holds the switch-return owner `price` from
`typescript_switch_return_weak_oracle`, followed by a statement that runs
when the module loads (`console.log('pricing loaded');`, issue #18074).
The `silver` arm changes `return 5;` to `return 7;`. The only related test
calls `price('silver')` and checks `expect(result).toBeLessThan(100)`.

## When

```bash
ripr check \
  --root fixtures/typescript_switch_return_module_load_statement/input \
  --diff fixtures/typescript_switch_return_module_load_statement/diff.patch \
  --mode fast --json
```

## Then

- the finding reads `infection_unknown`: the switch-return witness admits
  only inert declarations beside the owner, and a statement that runs at
  load is outside that shape.

## Must Not

- Credit the switch-return witness when the module runs code at load.
- Promote the finding or report the change as clean.
