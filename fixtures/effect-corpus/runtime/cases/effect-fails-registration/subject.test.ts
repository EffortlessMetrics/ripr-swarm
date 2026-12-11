import { expect, it } from "@effect/vitest"
import { Effect } from "effect"
import { decide } from "./subject.js"
it.effect.fails("an expected failure is inverted by Vitest", () =>
  Effect.map(decide(10), value => expect(value).toBe("blocked")))
