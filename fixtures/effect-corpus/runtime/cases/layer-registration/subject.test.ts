import { expect, layer } from "@effect/vitest"
import { Effect } from "effect"
import { accept, live } from "./subject.js"
layer(live)("shared service layer", (it) => {
  it.effect("uses the enhanced callback test API", () => Effect.gen(function* () {
    expect(yield* accept(10)).toBe(true)
  }))
})
