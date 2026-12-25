import { expect, it } from "@effect/vitest"
import { Effect } from "effect"
import { decide } from "./subject.js"
it.effect("discards the inner Effect", () => Effect.gen(function* () {
  decide(10)
  expect(true).toBe(true)
}))
