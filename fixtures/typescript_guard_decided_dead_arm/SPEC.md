# Fixture: typescript_guard_decided_dead_arm

Spec: RIPR-SPEC-0243

Additional contract: #18937.

## Given

`label` returns `"Stryker was here!"` in the `hash === ""` arm where it
returned `""`. An earlier guard (`if (!hash || hash === "#")`) returns for
every falsy or `"#"` hash, so past it `hash === ""` is always false and
that arm can never run. The only test asserts the live arm's result for
`"abc"` with an exact-value matcher.

## When

Analyze the committed change in `diff.patch` with the TypeScript adapter.

## Then

The finding is `infection_unknown` under the `guard_decided_condition`
shape, never `exposed`. The honesty corpus independently rejects
promotion to `exposed`, even if the golden report is regenerated.

## Must Not

- Credit an exact oracle on the live arm for an edit to the dead arm or
  to the condition the guard already decides.
- Infer a runtime mutation result from static evidence.
