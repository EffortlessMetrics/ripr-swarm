import { expect, it } from "vitest";
import { order } from "./order";

it("orders the numbers", () => {
  expect(order([3, 1, 3])).toEqual([1, 3, 3]);
});
