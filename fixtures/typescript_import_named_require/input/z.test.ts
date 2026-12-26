import { expect, it } from "vitest";
import { increment } from "./z";

it("increments by two", () => {
  expect(increment(1)).toBe(3);
});
