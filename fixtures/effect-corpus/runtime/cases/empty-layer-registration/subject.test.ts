import { expect, layer } from "@effect/vitest"
import { Effect, Layer } from "effect"
import { decide } from "./subject.js"

layer(Layer.empty)((it) => {
  it.effect("an empty layer executes the boundary observer", () => Effect.gen(function* () {
    const value = yield* decide(10)
    expect(value).toBe("eligible")
  }))
})
