import { expect, it } from "@effect/vitest"
import { Effect } from "effect"
import { decide } from "./subject.js"
it.effect("sync returns an Effect as a value", () =>
  Effect.map(Effect.sync(() => decide(10)), nested => expect(Effect.isEffect(nested)).toBe(true)))
