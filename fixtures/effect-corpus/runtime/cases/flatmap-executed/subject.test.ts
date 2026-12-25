import { expect, it } from "@effect/vitest"
import { Effect } from "effect"
import { decide } from "./subject.js"
it.effect("flatMap executes the nested Effect", () =>
  Effect.flatMap(Effect.succeed(10), value =>
    Effect.map(decide(value), result => expect(result).toBe("eligible"))))
