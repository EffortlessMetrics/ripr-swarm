# Fixture: typescript_loop_scale_zero_input

Spec: RIPR-SPEC-0243

Additional contract: RIPR-SPEC-0108; #20152 case 1.

## Given

The changed line scales each loop element in `sum(xs)`
(`t += x * 2` becoming `t += x * 3`). The only related test calls
`sum([0])` and asserts the exact value `0`.

## When

Analyze the committed change in `diff.patch` with the TypeScript adapter.

## Then

One `weakly_exposed` finding: the loop body runs, but `0 * 2 === 0 * 3`,
so the returned total is `0` on both versions and the exact assertion
cannot tell the edit apart. The loop-scale reader (#20152 case 1) sums
the tested array literal under both factors.

Separate executed evidence (not a ripr claim): the test passes with
`t += x * 2;` and with `t += x * 3;` by construction (`0 * 2 === 0 * 3`);
the #19787 review executed its own versions of this shape under Node 24
and saw the test green both ways.

## Must Not

- Promote the exact assertion on `sum([0])` into credit for the scaled
  term.
- Infer a runtime mutation result from static evidence.
