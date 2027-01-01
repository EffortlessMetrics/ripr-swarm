import { expect, it } from "vitest";
import { reserve } from "../src/m";

it("refuses the limit", () => {
  expect(() => reserve(10)).toThrow("Invalid");
});
