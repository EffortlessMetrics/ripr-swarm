# Fixture: typescript_exported_class_member_entry

Spec: RIPR-SPEC-0243

## Given

Two shapes from the TypeScript framework sweep (#17560):

- `src/queue.ts`: the module-private `validate` is called only from the
  constructor of `export default class Queue` (sindresorhus/p-queue
  `validateRateLimit`). A Vitest test runs `new Queue({ interval: 0, strict:
  true })` and pins the thrown message.
- `src/parse.ts` exports `parseAuth`; only the `username` getter of the
  exported class `Url` in `src/url.ts` calls it (unjs/ufo `$URL.username`).
  A Vitest test reads `new Url('alice:secret').username` and pins it.

The diff changes the thrown message in `validate` and the separator in
`parseAuth`. No test calls either helper by name.

## When

```bash
cargo xtask fixtures typescript_exported_class_member_entry
```

## Then

- `validate` is related to the `Queue` test through the class constructor
  entry and reads `static_unknown`, naming `Queue.constructor` as a
  same-module caller.
- `parseAuth` is related to the `Url` test through the getter entry of the
  importing module and reads `static_unknown`, naming `Url.username` as a
  cross-module caller.

## Must Not

- Read `no_static_path` or "0 related tests" for either helper.
- Reach `exposed` through the class member entry, or start a repair from it.
- Use mutation-runtime outcome vocabulary reserved for real mutation execution.
