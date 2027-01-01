# Fixture: typescript_guard_skipped_after_bare_return

Spec: RIPR-SPEC-0243

## Given

`src/price.ts` is written without semicolons and leaves early with a bare
`return`. JavaScript ends that statement at the line break, so
`if (!coupon) return` is a whole early exit and the `if (qty === 1)` head
starts a statement of its own. The only test calls `price(1)` and expects
`undefined`. The diff changes the value returned past the guard.

## When

Analyze the edit in `diff.patch` with the TypeScript adapter.

## Then

The finding on line 4 is `reachable_unrevealed`, as it is when the guard is
written `return;`: the tested call leaves through the guard.

```expected-classes
probe:src_price.ts:typescript_preview:626f5e7c -> reachable_unrevealed
```

## Must Not

- Credit an assertion that only takes the early return to the changed line.
- Read a bare `return` at a line end as joining the `if` below it.
