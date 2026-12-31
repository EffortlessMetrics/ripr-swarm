import { expect, it } from "vitest";
import { size } from "./size";

it("sizes", () => {
  expect(size(5)).toBe(2);
});
