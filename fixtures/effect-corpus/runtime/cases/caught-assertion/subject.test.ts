import { expect, it } from "@effect/vitest"
import { Effect } from "effect"
import { decide } from "./subject.js"
import { recoverCause } from "@effect-corpus/version"
it.effect("recovers an assertion defect", () => recoverCause(
  Effect.map(decide(10), value => expect(value).toBe("eligible")),
  () => Effect.void
))
