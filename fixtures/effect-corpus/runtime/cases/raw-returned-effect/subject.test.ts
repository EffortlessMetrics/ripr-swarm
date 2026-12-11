import { expect, it } from "vitest"
import { Effect } from "effect"
import { decide } from "./subject.js"
it("a raw test returns an unexecuted Effect", () => {
  return Effect.map(decide(10), value => expect(value).toBe("eligible"))
})
