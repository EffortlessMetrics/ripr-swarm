import { expect, it } from "vitest";
import { order } from "./order";

it("orders the numbers", () => {
  expect(order([10, 9])).toEqual([10, 9]);
});
