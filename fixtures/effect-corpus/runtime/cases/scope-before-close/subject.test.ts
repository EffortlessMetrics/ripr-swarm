import { expect, it } from "@effect/vitest"
import { Effect, Ref } from "effect"
import { acquire } from "./subject.js"
it.effect("asserts before cleanup", () => Effect.gen(function* () {
  const closed = yield* Ref.make(0)
  yield* Effect.scoped(Effect.gen(function* () {
    yield* acquire(closed)
    expect(yield* Ref.get(closed)).toBe(0)
  }))
}))
