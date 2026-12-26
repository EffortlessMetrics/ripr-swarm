# Fixture: typescript_class_field_boundary

Spec: RIPR-SPEC-0027

Additional contract: #21925.

## Given

The only data field in `App` starts at 10. Two Vitest tests check the
return values of `new App().handle(10)` and `new App().handle(9)`. Changing
`n > this.max` to `n >= this.max` changes the first result from 200 to 413.
The second result stays at 200.

## When

```bash
ripr check \
  --root fixtures/typescript_class_field_boundary/input \
  --diff fixtures/typescript_class_field_boundary/diff.patch \
  --mode fast
```

## Then

The finding reads `exposed`. The assertion at 10 distinguishes the two
versions. The assertion at 9 supplies no such evidence.

## Must Not

- Attribute the change to the assertion at 9 or offer a guided repair.

```expected-classes
probe:src_m.ts:typescript_preview:2178c412 -> exposed
```
