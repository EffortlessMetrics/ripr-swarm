import { expect, it } from "@effect/vitest"
import { Effect } from "effect"
import { decide } from "./subject.js"
it.effect("map preserves a nested Effect value", () => Effect.gen(function* () {
  const nested = yield* Effect.map(Effect.succeed(10), decide)
  expect(Effect.isEffect(nested)).toBe(true)
}))
