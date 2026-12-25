# Fixture: typescript_statement_deleted_with_branch

Spec: RIPR-SPEC-0156

Additional contract: #20891.

## Given

`layout(size, log)` marks a page wide and logs it when `size > 50`. The edit empties that branch. The only test asserts the whole result of `layout(10, [])`, which never takes the branch.

## When

Analyze the committed change in `diff.patch` with the TypeScript adapter.

## Then

The changed condition is `weakly_exposed`, and so are the two deleted statements `page.wide = true;` and `log.push("wide");`: each ran only on an input that takes the branch, and no such input is shown. Each asks for an input that takes the branch.
The honesty corpus independently rejects promotion to `exposed`, even if the
golden report is regenerated.

## Must Not

- Credit an exact assertion on the owner's result for a statement deleted with its branch while the branch's own row is not credited.
- Infer a runtime mutation result from static evidence.
