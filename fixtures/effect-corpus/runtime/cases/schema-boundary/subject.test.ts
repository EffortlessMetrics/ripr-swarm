import { expect, it } from "@effect/vitest"
import { Effect } from "effect"
import { decode } from "./subject.js"
it.effect("accepts the schema boundary", () => Effect.gen(function* () {
  expect(yield* decode(18)).toBe(18)
}))
