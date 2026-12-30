import { expect, it } from "@effect/vitest"
import { Effect, Stream } from "effect"
import { values } from "./subject.js"
it.effect("observes finite stream values", () => Effect.gen(function* () {
  expect(Array.from(yield* Stream.runCollect(values))).toEqual([2, 4, 6])
}))
