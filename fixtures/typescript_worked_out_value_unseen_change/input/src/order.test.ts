import { expect, it } from "vitest";
import { order } from "./order";

it("orders the numbers", () => {
  const text = order([1, 1]).join();
  expect(text).toBe("1,1");
});
