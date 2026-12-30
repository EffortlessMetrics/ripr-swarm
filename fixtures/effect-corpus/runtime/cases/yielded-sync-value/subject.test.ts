import { expect, it } from "@effect/vitest"
import { Effect } from "effect"
import { decide } from "./subject.js"
it.effect("observes the yielded value", () => Effect.gen(function* () {
  expect(yield* decide(10)).toBe("eligible")
}))
