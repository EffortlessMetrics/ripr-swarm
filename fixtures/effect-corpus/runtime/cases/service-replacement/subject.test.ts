import { expect, it } from "@effect/vitest"
import { Effect, Layer } from "effect"
import { Threshold } from "@effect-corpus/version"
import { accept, live } from "./subject.js"
it.effect("replaces the production service layer", () => Effect.gen(function* () {
  const fake = Layer.succeed(Threshold, { limit: 10 })
  expect(yield* accept(10).pipe(Effect.provide(fake))).toBe(true)
}))
