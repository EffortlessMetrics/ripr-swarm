import { expect, it } from "vitest";
import { total } from "./m";

it("returns the expected value", () => {
  expect(total(4)).toBe(9);
});
