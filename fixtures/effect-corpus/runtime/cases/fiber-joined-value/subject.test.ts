import { expect, it } from "@effect/vitest"
import { Effect, Fiber } from "effect"
import { forkChild } from "@effect-corpus/version"
import { child } from "./subject.js"
it.effect("joins and observes the child", () => Effect.gen(function* () {
  const fiber = yield* forkChild(child)
  expect(yield* Fiber.join(fiber)).toBe(42)
}))
