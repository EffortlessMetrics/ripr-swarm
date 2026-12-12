import { expect, it } from "@effect/vitest"
import { Effect } from "effect"
import { decide } from "./subject.js"
it("awaits and asserts the asynchronous boundary", async () => {
  expect(await Effect.runPromise(decide(10))).toBe("eligible")
})
