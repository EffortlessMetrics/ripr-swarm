import { expect, it } from "@effect/vitest"
import { Effect, Exit } from "effect"
import { request } from "./subject.js"
import { recover } from "@effect-corpus/version"
it.effect("recovery erases the error payload", () => Effect.gen(function* () {
  expect(yield* recover(request(), () => Effect.succeed("fallback"))).toBe("fallback")
}))
