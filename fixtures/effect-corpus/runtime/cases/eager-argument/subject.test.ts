import { expect, it } from "@effect/vitest"
import { Effect } from "effect"
import { record } from "./subject.js"
it("evaluates a JavaScript argument before constructing Effect.succeed", () => {
  const values: number[] = []
  Effect.succeed(record(values))
  expect(values).toEqual([10])
})
