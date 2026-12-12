import { expect, it } from "@effect/vitest"
import { Effect } from "effect"
import { retry } from "./subject.js"
it.effect("retries enough times to reach success", () => Effect.gen(function* () {
  let attempts = 0
  const attempt = Effect.suspend(() => ++attempts < 3 ? Effect.fail("again") : Effect.succeed("ready"))
  expect(yield* retry(attempt)).toBe("ready")
  expect(attempts).toBe(3)
}))
