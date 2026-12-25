import { expect, it } from "@effect/vitest"
import { Effect } from "effect"
import { decide } from "./subject.js"
it.effect("suspend executes the returned Effect", () =>
  Effect.map(Effect.suspend(() => decide(10)), value => expect(value).toBe("eligible")))
