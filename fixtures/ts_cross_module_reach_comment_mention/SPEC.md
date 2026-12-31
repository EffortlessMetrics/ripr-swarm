# Fixture: ts_cross_module_reach_comment_mention

Spec: RIPR-SPEC-0243

Issue: #18983

## Given

`src/a.ts` exports `decodeThing`, whose replacement string the diff changes
from `"%2F"` to `""`. `src/b.ts` imports `decodeThing` and exports
`normalize`, which bare-calls it and also names it in a line comment
(``(see `decodeThing`)``) and a block comment. The only test imports
`normalize` and asserts `expect(normalize("ab")).toBe("/ab")`; no test
calls `decodeThing` itself.

## When

`ripr check --root input --diff ../diff.patch --format json --mode fast`
exercises the production CLI.

## Then

A word inside a comment is not a use of the binding, so the cross-module
caller edge stands exactly as in `ts_cross_module_reach_chain`: reach is
`yes` and the finding is `static_unknown`, saying the tests reach it "only
through cross-module callers (`normalize`)".

## Must Not

- Report `no_static_path` because a comment in the caller names the callee.
- Report `exposed`, or start a repair, from this reach alone: `"ab"` holds
  nothing to replace, so the test passes on both versions. A test that tells
  them apart is `ts_cross_module_caller_notices`.
