import { expect, it } from "@effect/vitest"
import { construct } from "./subject.js"
it("an eager generator runs its synchronous prefix", () => {
  const values: number[] = []
  construct(values)
  expect(values).toEqual([42])
})
