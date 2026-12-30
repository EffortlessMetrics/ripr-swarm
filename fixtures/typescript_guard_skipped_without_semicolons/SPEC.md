# Fixture: typescript_guard_skipped_without_semicolons

Spec: RIPR-SPEC-0243

diff --git a/src/price.ts b/src/price.ts
--- a/src/price.ts
+++ b/src/price.ts
@@ -3,5 +3,5 @@ export function price(qty: number, coupon?: string): number {
   if (coupon === 'HALF') {
-    total = total / 3
+    total = total / 2
   }
   return total
 }

## Given

`src/price.ts` is written without semicolons, so `let total = qty * 10` ends
at its line break and the `if (coupon === 'HALF')` head starts the next line.
The only test calls `price(3, 'FULL')` and expects the fallthrough value. The
diff changes the assignment inside the guarded block.

## When

Analyze the edit in `diff.patch` with the TypeScript adapter.

## Then

The finding on line 4 is `reachable_unrevealed`. The guard is read the same
as it is when the earlier statement ends in a semicolon: `'FULL'` provably
skips the `'HALF'` block and the assertion cannot notice the change.

```expected-classes
probe:src_price.ts:typescript_preview:6c65f07a -> reachable_unrevealed
```

## Must Not

- Credit an assertion on the fallthrough value to the changed block.
- Read an `if` head after a line that leaves its statement open (an operator,
  a comma, a keyword such as `return`, or the head of another `if`, `for` or
  `while`) as a statement of its own.
