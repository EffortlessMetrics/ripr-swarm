import { expect, it } from "@effect/vitest"
import { Effect } from "effect"
import { decide } from "./subject.js"
it.effect.skip("a skipped Effect callback", () =>
  Effect.map(decide(10), value => expect(value).toBe("eligible")))
it("an active control", () => expect(true).toBe(true))
