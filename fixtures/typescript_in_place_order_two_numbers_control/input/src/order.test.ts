import { expect, it } from "vitest";
import { order } from "./order";

it("orders the numbers", () => {
  const text = order([1, 2]).join();
  console.log(text);
  expect(text).toBe("2,1");
});
