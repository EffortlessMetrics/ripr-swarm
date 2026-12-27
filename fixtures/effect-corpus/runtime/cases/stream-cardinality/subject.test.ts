import { expect, it } from "@effect/vitest"
import { Effect, Stream } from "effect"
import { values } from "./subject.js"
it.effect("only observes stream cardinality", () => Effect.gen(function* () {
  expect(Array.from(yield* Stream.runCollect(values)).length).toBe(3)
}))
