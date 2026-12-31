import { expect, it } from "vitest";
import { size } from "./size";

it("sizes", () => {
  expect(size([7])).toBe(1);
});
