import { expect, it } from "@effect/vitest"
import { Effect, Layer } from "effect"
import { Threshold } from "@effect-corpus/version"
import { accept, live } from "./subject.js"
it.effect("uses the production service layer", () => Effect.gen(function* () {
  expect(yield* accept(10).pipe(Effect.provide(live))).toBe(true)
}))
