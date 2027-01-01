# Fixture: javascript_environment_conditional_assertion

Spec: RIPR-SPEC-0243

Additional contract: RIPR-SPEC-0108; #17987.

## Given

A CommonJS owner returns `q * 3`; the change makes it `q * 4`. The only
`node:test` test asserts `assert.strictEqual(price(2), 6)` inside
`if (process.env.RUN_SLOW) { ... }`.

## When

Analyze the committed change in `diff.patch` with the TypeScript adapter.

## Then

The finding is `weakly_exposed`. The assertion runs only when the process
environment sets `RUN_SLOW`, which static analysis cannot read, so it
earns no credit (RIPR-SPEC-0243 rule 11, environment exception). The run
names the site with `typescript_conditional_assertion_withheld`.

Separate executed evidence (`node --test`, node 22, recorded for #17987):
the test exits 0 before the change and exits 0 after it.

The honesty corpus independently rejects promotion to `exposed`, even if
the golden report is regenerated.

## Must Not

- Credit a `node:assert` assertion that sits under a process-environment
  condition with no asserting `else` arm.
- Infer a runtime mutation result from static evidence.
