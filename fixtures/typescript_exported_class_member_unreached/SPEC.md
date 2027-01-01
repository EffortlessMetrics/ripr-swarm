# Fixture: typescript_exported_class_member_unreached

Spec: RIPR-SPEC-0243

## Given

The negative control for #17560. `src/queue.ts` exports `class Queue`, whose
members call three module-private helpers:

- the instance method `drain` calls `flushLimit`;
- the static method `make` calls `checkSize`;
- the setter `limit` calls `clamp`.

The only Vitest test constructs `new Queue(3)` and pins `size`. It never calls
`drain`, never calls `Queue.make` and never writes `limit`.

The diff changes a comparison in each helper.

## When

```bash
cargo xtask fixtures typescript_exported_class_member_unreached
```

## Then

- All three helpers read `no_static_path`: constructing the class runs none
  of those members. A static method or a setter is no class member entry.

## Must Not

- Relate the construction-only test to a helper reached only through a
  method, static method or setter it never runs.
- Use mutation-runtime outcome vocabulary reserved for real mutation execution.
