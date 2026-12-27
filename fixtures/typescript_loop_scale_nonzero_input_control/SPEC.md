# Fixture: typescript_loop_scale_nonzero_input_control

Spec: RIPR-SPEC-0243

Additional contract: RIPR-SPEC-0108; #20152 case 1.

## Given

The changed line scales each loop element in `sum(xs)`
(`t += x * 2` becoming `t += x * 3`). The only related test calls
`sum([2])` and asserts the exact value `6`.

## When

Analyze the committed change in `diff.patch` with the TypeScript adapter.

## Then

One `exposed` finding: `2 * 2 === 4` and `2 * 3 === 6`, so the tested
array's scaled total differs between versions and the exact assertion
discriminates the edit. The loop-scale reader (#20152 case 1) keeps the
credit a non-zero-sum input earns.

```expected-classes
probe:src_m.ts:typescript_preview:f58fbf34 -> exposed
```

## Must Not

- Withdraw credit from an input whose scaled elements sum differently
  under the two factors.
- Infer a runtime mutation result from static evidence.
