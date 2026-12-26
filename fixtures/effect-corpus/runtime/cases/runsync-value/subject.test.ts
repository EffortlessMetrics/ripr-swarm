import { expect, it } from "@effect/vitest"
import { Effect } from "effect"
import { decide } from "./subject.js"
it("runs and asserts the synchronous Effect", () => {
  expect(Effect.runSync(decide(10))).toBe("eligible")
})
