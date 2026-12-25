import { expect, it } from "@effect/vitest"
import { Effect } from "effect"
import { decide } from "./subject.js"
it.effect("asserts a replacement value", () => Effect.gen(function* () {
  expect(yield* Effect.as(decide(10), "done")).toBe("done")
}))
