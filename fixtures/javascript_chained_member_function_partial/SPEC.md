# Fixture: javascript_chained_member_function_partial

Spec: RIPR-SPEC-0243

## Given

An express-style CommonJS module assigns one function through a member assignment chain (`res.set = res.header = function header() {...}`, #17148). The adapter extracts no owner for a function at the end of an assignment chain, and a related test calls `res.header`.

## When

`cargo xtask fixtures javascript_chained_member_function_partial` analyzes the changed condition through the real CLI.

## Then

Analysis is partial: the language adapter discloses the unextracted `member-assigned function` for `lib/res.js`, so zero findings is not reported as a clean, complete result.

## Must Not

- Report "no changed line is behavior ripr checks (analysis complete)" for a changed function body.
- Invent an owner or test credit for the chained function.
