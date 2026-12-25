import { expect, it } from "@effect/vitest"
import { Effect } from "effect"
import { decide } from "./subject.js"
it.effect.each([10])("parameterized value %s", value =>
  Effect.map(decide(value), result => expect(result).toBe("eligible")))
