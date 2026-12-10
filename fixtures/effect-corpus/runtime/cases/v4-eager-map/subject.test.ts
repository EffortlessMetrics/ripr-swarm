import { expect, it } from "@effect/vitest"
import { construct } from "./subject.js"
it("mapEager runs a synchronous callback on construction", () => {
  const values: number[] = []
  construct(values)
  expect(values).toEqual([42])
})
