import { expect, it } from "@effect/vitest"
import { Effect, Ref } from "effect"
import { forkChild, TestClock } from "@effect-corpus/version"
import { delayed } from "./subject.js"
it.effect("observes completion at the virtual-time boundary", () => Effect.gen(function* () {
  const observed = yield* Ref.make(false)
  yield* forkChild(delayed.pipe(Effect.tap(() => Ref.set(observed, true))))
  yield* TestClock.adjust("1 second")
  expect(yield* Ref.get(observed)).toBe(true)
}))
