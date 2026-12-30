# Fixture: typescript_vitest_response_status_only

Spec: RIPR-SPEC-0243

Additional contract: RIPR-SPEC-0108; #21917.

## Given

A handler `total(n)` returns `new Response("total " + n * 3, { status: 200 })`.
The edit changes only the body, from `n * 2`. The one Vitest test compares
`(await total(2)).status` with `200`.

## When

Analyze the committed change in `diff.patch` with the TypeScript adapter.

## Then

The finding is `weakly_exposed`: the exact assertion reads the status, which the
body does not feed, so it passes on both versions. The finding says so and asks
for a check of the body.

The honesty corpus independently rejects promotion to `exposed`, even if
the golden report is regenerated. `crates/ripr/tests/typescript_response_body.rs`
supplies the controls: a test that reads the body keeps `exposed`.

## Must Not

- Credit an exact check of the status as observing the changed body.
- Infer a runtime mutation result from static evidence.
