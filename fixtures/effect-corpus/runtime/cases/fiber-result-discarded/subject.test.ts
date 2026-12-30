import { expect, it } from "@effect/vitest"
import { Effect, Fiber } from "effect"
import { forkChild } from "@effect-corpus/version"
import { child } from "./subject.js"
it.effect("joins but discards the child value", () => Effect.gen(function* () {
  const fiber = yield* forkChild(child)
  yield* Fiber.join(fiber)
  expect(true).toBe(true)
}))
