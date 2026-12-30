import { expect, it } from "@effect/vitest"
import { Effect } from "effect"
import { decide } from "./subject.js"
it("only constructs an Effect", () => {
  expect(Effect.isEffect(decide(10))).toBe(true)
})
