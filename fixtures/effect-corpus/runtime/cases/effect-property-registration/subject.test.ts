import { expect, it } from "@effect/vitest"
import { Effect, Schema } from "effect"
import { decide } from "./subject.js"
it.effect.prop("constant boundary property", [Schema.Literal(10)], ([value]) =>
  Effect.map(decide(value), result => {
    expect(result).toBe("eligible")
    return true
  }))
