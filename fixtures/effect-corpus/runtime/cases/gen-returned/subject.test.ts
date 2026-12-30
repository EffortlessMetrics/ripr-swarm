import { expect, it } from "@effect/vitest"
import { Effect } from "effect"
import { decide } from "./subject.js"
it.effect("returns an Effect as a successful value", () => Effect.gen(function* () {
  return decide(10)
}))
