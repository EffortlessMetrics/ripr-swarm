# Fixture: typescript_render_seen

Spec: RIPR-SPEC-0471

Additional contract: rule 1, #17571.

## Given

A React component shows `(cents / 1000).toFixed(2)`. The changed line divided
by 100 before. One test renders the component with `cents={0}`, another with `cents={250}`.

## When

Analyze the committed change in `diff.patch` with the TypeScript adapter.

## Then

A second test renders `cents={250}`, which shows `0.25` on the new version and
showed `2.50` on the old one. The finding stays `exposed`.

## Must Not

- Withdraw credit because another test does not notice the change.
- Infer a runtime mutation result from static evidence.
