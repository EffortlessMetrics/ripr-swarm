# Fixture: typescript_environment_early_return_assertion

Spec: RIPR-SPEC-0243

Additional contract: RIPR-SPEC-0108; #17987.

## Given

An owner returns `qty * 5`; the change makes it `qty * 6`. The only test
starts with `if (!process.env.NEVER_SET_X) return;` and then asserts
`expect(price(2)).toBe(10)`.

## When

Analyze the committed change in `diff.patch` with the TypeScript adapter.

## Then

The finding is `weakly_exposed`. The assertion runs only when the process
environment makes the guard fall through, which static analysis cannot
read, so it earns no credit (RIPR-SPEC-0243 rule 11, environment
exception). The run names the site with
`typescript_conditional_assertion_withheld`.

Separate executed evidence (vitest 5.1.2, node 22, recorded for #17987): the
test exits 0 before the change and exits 0 after it.

The honesty corpus independently rejects promotion to `exposed`, even if
the golden report is regenerated.

## Must Not

- Credit an assertion that follows an early `return` guarded by a
  process-environment read.
- Infer a runtime mutation result from static evidence.
