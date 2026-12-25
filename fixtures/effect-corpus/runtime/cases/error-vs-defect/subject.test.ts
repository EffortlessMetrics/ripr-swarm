import { expect, it } from "@effect/vitest"
import { Effect, Exit } from "effect"
import { request } from "./subject.js"
it.effect("distinguishes typed failure from defect", () => Effect.gen(function* () {
  expect(yield* Effect.exit(request())).toStrictEqual(Exit.fail("denied"))
}))
