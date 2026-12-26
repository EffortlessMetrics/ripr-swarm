import { Effect } from "effect"
export const construct = Effect.fnUntracedEager(function* (values: number[]) {
  values.push(42)
  yield* Effect.succeed(1)
})
