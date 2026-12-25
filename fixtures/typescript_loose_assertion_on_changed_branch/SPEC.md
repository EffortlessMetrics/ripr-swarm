# Fixture: typescript_loose_assertion_on_changed_branch

Spec: RIPR-SPEC-0243

Additional contract: a change the tested inputs cannot show, #20696.

## Given

`label` returns `'zero'` for `0`. One test asserts `label(5)` exactly, the other
runs `expect(label(0)).toBeTruthy()`. The changed line is the text `'zero'`.

## When

Analyze the committed change in `diff.patch` with the TypeScript adapter.

## Then

The exact assertion reads another branch. The one that reaches the changed text
passes for `'zero'` and for `'none'`, so the finding is not `exposed`. For a changed
literal return the class is `infection_unknown`.

## Must Not

- Report `exposed`.
