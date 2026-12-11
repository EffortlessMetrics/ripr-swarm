import { expect, it } from "@effect/vitest"
import { Effect, Ref } from "effect"
import { acquire } from "./subject.js"
it.effect("observes cleanup after the inner scope closes", () => Effect.gen(function* () {
  const closed = yield* Ref.make(0)
  yield* Effect.scoped(acquire(closed))
  expect(yield* Ref.get(closed)).toBe(1)
}))
