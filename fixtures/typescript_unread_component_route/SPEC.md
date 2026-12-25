# Fixture: typescript_unread_component_route

Spec: RIPR-SPEC-0243

Additional contract: rule 21c, #20700.

## Given

`src/Counter.vue` imports `formatLabel` from `src/label.ts`. The only test
mounts `Counter.vue` and asserts the rendered text. The changed line is
`count > 1` to `count >= 1` in `formatLabel`.

## When

Analyze the committed change in `diff.patch` with the TypeScript adapter.

## Then

ripr does not read `.vue` files, so it cannot tell whether the mounted test
notices the change. The finding is `static_unknown`, names `src/Counter.vue`,
relates no test, and the run is incomplete with a
`typescript_unread_component_route` limitation.

## Must Not

- Report `no_static_path` on a complete run, or ask for a new test.
- Relate or credit the mounted test.
