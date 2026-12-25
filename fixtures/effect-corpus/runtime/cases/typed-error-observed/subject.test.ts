import { expect, it } from "@effect/vitest"
import { Effect, Exit } from "effect"
import { request } from "./subject.js"
it.effect("observes the full failure payload", () => Effect.gen(function* () {
  expect(yield* Effect.exit(request())).toStrictEqual(Exit.fail({ _tag: "Denied", code: 403 }))
}))
