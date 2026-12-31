# Fixture: typescript_new_function_early_exit_taken

Spec: RIPR-SPEC-0243

Additional contract: RIPR-SPEC-0108; #22434.

## Given

The change adds `plural(x)` whole: `if (x === 1) return "one";` and then
`return x + "s";`. The only related test calls `plural(1)` and asserts the
exact value `"one"`.

## When

Analyze the committed change in `diff.patch` with the TypeScript adapter.

## Then

The last line, `return x + "s";`, reads `reachable_unrevealed`: the only
related call satisfies `x === 1` and returns before it, so the line never runs
under the tests. The early exit is read in a function the diff adds whole even
though the hunk is wider than one line, because no old version of the
function exists on which a call could have got past it (#17978 keeps the
one-line limit for a function that already existed).

Separate executed evidence (not a ripr claim): vitest on this tree passes with
`x + "s"` and with any other last line, since `plural(1)` never runs it.

## Must Not

- Promote the exact assertion on `plural(1)` into credit for a line that call
  returns before.
- Infer a runtime mutation result from static evidence.
